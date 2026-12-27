//! The codex: the entries a character has found, and what the game's own
//! records say about each one.
//!
//! Area scripts, travel points and titles grant entries by record name
//! (`cdx.planets.tython`). Each is found once per character and gives
//! experience by the entry's own level. [`Found`] is what a character has
//! (`codex.txt` in their save folder); [`Catalog`] is every entry there is.

use std::collections::{BTreeMap, HashMap, HashSet};

use fmt_swtor::gom::fields::{Fields, Value};
use fmt_swtor::gom::known::CodexRecord;
use fmt_swtor::stb;
use swtor_world::catalog::{PrototypeCatalog, field, object_field};

/// A record's localized strings, and one string's id in its table.
const STRINGS: u64 = 0x4000_0013_a787_ee87;
const STRING_ID: u64 = 0x4000_0011_5ce8_7488;
/// The keys an entry keeps its strings under: 64-bit FNV-1a hashes of `NAME`
/// and `TEXT`.
const NAME: i64 = -2_761_358_831_308_646_330;
const TEXT: i64 = 1_078_249_248_256_508_798;

/// Story classes the entry is for (`cdxClassesLookupList`).
const CLASSES: u64 = 0x4000_0010_36f1_a22d;
/// Marks an entry the game leaves out of its totals (`cdxUncountedTestData`).
const UNCOUNTED: u64 = 0x4000_000a_b393_3a1a;

/// The factions an entry names: 64-bit FNV-1a hashes of `REPUBLIC` and
/// `EMPIRE`, as for NPCs.
const REPUBLIC: i64 = 1_086_966_210_362_573_345;
const EMPIRE: i64 = -1_855_280_666_668_608_219;

/// Experience for entries of level 1 to 4. From swtor-dx12-emu's captures of
/// the live game, not checked by us.
const EXPERIENCE: [u32; 4] = [90, 220, 355, 505];
/// What each level above 4 adds. An estimate: the last captured step, carried
/// on.
const EXPERIENCE_STEP: u32 = 150;

/// The experience for finding an entry of `level`. An entry without a level
/// gives none.
pub fn experience(level: i64) -> u32 {
    let Some(above_first) = level.checked_sub(1).and_then(|l| usize::try_from(l).ok()) else {
        return 0;
    };
    EXPERIENCE.get(above_first).copied().unwrap_or_else(|| {
        let last = EXPERIENCE.len() - 1;
        let steps = u32::try_from(above_first - last).unwrap_or(u32::MAX);
        EXPERIENCE[last].saturating_add(steps.saturating_mul(EXPERIENCE_STEP))
    })
}

fn key(name: &str) -> String {
    name.trim().to_ascii_lowercase()
}

/// The entries a character has found, and which they have not read yet.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Found {
    /// Record name to whether it is still unread.
    entries: BTreeMap<String, bool>,
}

impl Found {
    /// Adds an entry, unread. `false` when the character already has it.
    pub fn add(&mut self, name: &str) -> bool {
        let key = key(name);
        if key.is_empty() || self.entries.contains_key(&key) {
            return false;
        }
        self.entries.insert(key, true);
        true
    }

    pub fn has(&self, name: &str) -> bool {
        self.entries.contains_key(&key(name))
    }

    pub(crate) fn has_key(&self, key: &str) -> bool {
        self.entries.contains_key(key)
    }

    pub fn is_unread(&self, name: &str) -> bool {
        self.entries.get(&key(name)).copied().unwrap_or(false)
    }

    /// Marks an entry read. `false` when nothing changed.
    pub fn read(&mut self, name: &str) -> bool {
        match self.entries.get_mut(&key(name)) {
            Some(unread) => std::mem::take(unread),
            None => false,
        }
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// One `entry <record>` or `new <record>` line for each.
    pub fn to_text(&self) -> String {
        let mut out = String::new();
        for (name, unread) in &self.entries {
            out.push_str(if *unread { "new " } else { "entry " });
            out.push_str(name);
            out.push('\n');
        }
        out
    }

    /// Reads [`to_text`](Self::to_text)'s lines, passing over any other.
    pub fn from_text(text: &str) -> Self {
        let mut entries = BTreeMap::new();
        for line in text.lines() {
            let Some((kind, name)) = line.trim().split_once(' ') else {
                continue;
            };
            let unread = match kind {
                "new" => true,
                "entry" => false,
                _ => continue,
            };
            let name = key(name);
            if !name.is_empty() {
                entries.insert(name, unread);
            }
        }
        Self { entries }
    }
}

/// One entry, from its record.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Entry {
    /// Its number for the interface, stable while the game runs.
    pub id: u32,
    /// Its record, `cdx.planets.tython`.
    pub name: String,
    pub title: String,
    pub text: String,
    pub image: String,
    pub level: i64,
    faction: Option<i64>,
    /// The story classes it is for (`jedi_knight`); empty for everyone.
    classes: Vec<&'static str>,
    counted: bool,
    /// Precomputed normalized record name (`key(&name)`) for fast lookups and sorting.
    name_key: String,
    /// Precomputed lowercase title for allocation-free category sorting.
    title_lower: String,
}

impl Entry {
    /// `cdx.planets`.
    pub fn category(&self) -> &str {
        self.name
            .match_indices('.')
            .nth(1)
            .map_or(&self.name, |(at, _)| &self.name[..at])
    }

    /// Whether a character's total counts it.
    fn counts_for(&self, who: &Reader) -> bool {
        let faction = match self.faction {
            Some(REPUBLIC) => who.republic,
            Some(EMPIRE) => !who.republic,
            _ => true,
        };
        faction && self.counted && (self.classes.is_empty() || self.classes.contains(&who.class))
    }
}

/// The character whose codex it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reader {
    class: &'static str,
    republic: bool,
}

impl Reader {
    /// A character of the story class `class`, by its record's name or by the
    /// one OpenHero's saves use (`jedi_wizard`). `None` for any other class.
    pub fn new(class: &str, republic: bool) -> Option<Self> {
        story_class(class).map(|class| Self { class, republic })
    }
}

/// A story class as its `class.pc.*` record is named.
fn story_class(name: &str) -> Option<&'static str> {
    Some(match name {
        "jedi_knight" => "jedi_knight",
        "jedi_consular" | "jedi_wizard" => "jedi_consular",
        "trooper" => "trooper",
        "smuggler" => "smuggler",
        "sith_warrior" => "sith_warrior",
        "sith_inquisitor" | "sith_sorcerer" => "sith_inquisitor",
        "bounty_hunter" => "bounty_hunter",
        "agent" | "imperial_agent" | "spy" => "agent",
        _ => return None,
    })
}

/// One category as a character sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Category<'a> {
    /// `cdx.planets`.
    pub name: &'a str,
    pub title: String,
    /// The entries the character has found.
    pub found: Vec<&'a Entry>,
    /// How many there are for the character to find.
    pub total: usize,
}

/// Every codex entry of the install.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Catalog {
    entries: Vec<Entry>,
    by_name: HashMap<String, usize>,
}

impl Catalog {
    /// Reads every `cdx.` record and its text. Some thousands of records, so
    /// it belongs on a worker thread.
    pub fn load(install: &tor_vfs::Install, catalog: &PrototypeCatalog) -> Self {
        let records = catalog.records_starting_with(install, "cdx.");
        let class_ids: HashSet<u64> = records
            .iter()
            .flat_map(|(_, _, fields)| class_ids(fields))
            .collect();
        let classes = catalog.names_by_ids(install, class_ids);
        let bytes = install.read(&stb::path("en-us", "cdx"));
        let texts: HashMap<u64, String> = match &bytes {
            Some(Ok(bytes)) => stb::read(bytes)
                .unwrap_or_default()
                .into_iter()
                .map(|e| (e.id, e.text.to_string()))
                .collect(),
            _ => HashMap::new(),
        };
        Self::from_records(
            records.iter().map(|(_, name, fields)| (&**name, fields)),
            &texts,
            &classes,
        )
    }

    fn from_records<'a>(
        records: impl IntoIterator<Item = (&'a str, &'a Fields)>,
        texts: &HashMap<u64, String>,
        classes: &HashMap<u64, String>,
    ) -> Self {
        let mut out = Self::default();
        for (name, fields) in records {
            let mut parts = name.split('.').skip(1);
            let (Some(category), Some(_)) = (parts.next(), parts.next()) else {
                continue;
            };
            if matches!(category, "" | "test" | "support") {
                continue;
            }
            let record = CodexRecord::from_fields(fields);
            let text = |key| {
                string_id(fields, key)
                    .and_then(|id| texts.get(&id))
                    .map(|t| t.trim())
                    .filter(|t| !t.is_empty())
                    .map(str::to_string)
            };
            let at = out.entries.len();
            let title = text(NAME)
                .unwrap_or_else(|| readable(name.rsplit('.').next().unwrap_or(name)));
            let name_key = key(name);
            let title_lower = title.to_lowercase();
            out.entries.push(Entry {
                id: u32::try_from(at + 1).unwrap_or(u32::MAX),
                name: name.to_string(),
                title,
                text: text(TEXT).unwrap_or_default(),
                // The movie finds the picture by its name; an entry without
                // one of its own has its record's.
                image: record.image.unwrap_or_else(|| name.to_string()),
                level: record.level.unwrap_or(0),
                faction: record.faction,
                classes: story_classes(fields, classes),
                counted: !matches!(field(fields, UNCOUNTED), Some(Value::Bool(true))),
                name_key: name_key.clone(),
                title_lower,
            });
            out.by_name.insert(name_key, at);
        }
        out
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn entry(&self, name: &str) -> Option<&Entry> {
        self.by_name.get(&key(name)).map(|at| &self.entries[*at])
    }

    pub fn by_id(&self, id: u32) -> Option<&Entry> {
        let entry = id
            .checked_sub(1)
            .and_then(|i| self.entries.get(i as usize))
            .filter(|e| e.id == id);
        if entry.is_some() {
            return entry;
        }
        debug_assert!(
            self.entries.iter().all(|e| e.id != id),
            "codex entry id {id} is not at index {}",
            id.saturating_sub(1)
        );
        self.entries.iter().find(|e| e.id == id)
    }

    /// The categories as `who` sees them, with only what they have `found`.
    /// Entries of the area they are in come first, then by title.
    pub fn categories(&self, found: &Found, who: &Reader, area: &str) -> Vec<Category<'_>> {
        let area: String = area
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() {
                    c.to_ascii_lowercase()
                } else {
                    '_'
                }
            })
            .collect();
        let mut out: BTreeMap<&str, Category> = BTreeMap::new();
        for entry in &self.entries {
            let has = found.has_key(&entry.name_key);
            // One found counts even where the character was not meant to
            // find it, so that no one has more than there are.
            if !has && !entry.counts_for(who) {
                continue;
            }
            let name = entry.category();
            let category = out.entry(name).or_insert_with(|| Category {
                name,
                title: readable(name.trim_start_matches("cdx.")),
                found: Vec::new(),
                total: 0,
            });
            category.total += 1;
            if has {
                category.found.push(entry);
            }
        }
        let mut out: Vec<Category> = out.into_values().collect();
        for category in &mut out {
            category.found.sort_by(|a, b| {
                let a_here = !area.is_empty() && a.name_key.contains(&area);
                let b_here = !area.is_empty() && b.name_key.contains(&area);
                (!a_here, a.title_lower.as_str()).cmp(&(!b_here, b.title_lower.as_str()))
            });
        }
        out
    }
}

/// The ids of the classes an entry is for.
fn class_ids(fields: &Fields) -> Vec<u64> {
    let Some(Value::Map(entries)) = field(fields, CLASSES) else {
        return Vec::new();
    };
    entries
        .iter()
        .filter(|(_, on)| !matches!(on, Value::Bool(false)))
        .filter_map(|(id, _)| match id {
            Value::Ref(id) | Value::Ref2(id) => Some(*id),
            Value::Int(id) => Some(id.cast_unsigned()),
            _ => None,
        })
        .collect()
}

/// The story classes an entry is for. Empty, so for everyone, when any of
/// them is something other than a story class.
fn story_classes(fields: &Fields, names: &HashMap<u64, String>) -> Vec<&'static str> {
    class_ids(fields)
        .iter()
        .map(|id| story_class(names.get(id)?.strip_prefix("class.pc.")?))
        .collect::<Option<Vec<_>>>()
        .unwrap_or_default()
}

fn string_id(fields: &Fields, key: i64) -> Option<u64> {
    let Some(Value::Map(strings)) = field(fields, STRINGS) else {
        return None;
    };
    let (_, string) = strings
        .iter()
        .find(|(k, _)| matches!(k, Value::Int(k) if *k == key))?;
    match object_field(string, STRING_ID)? {
        Value::Int(id) => u64::try_from(*id).ok(),
        Value::Ref(id) | Value::Ref2(id) => Some(*id),
        _ => None,
    }
}

/// `persons_of_note` as `Persons Of Note`.
fn readable(raw: &str) -> String {
    raw.split('_')
        .filter_map(|word| {
            let mut chars = word.chars();
            let first = chars.next()?;
            Some(first.to_uppercase().chain(chars).collect::<String>())
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use fmt_swtor::gom::fields::Field;
    use fmt_swtor::gom::known::{CDX_FACTION, CDX_IMAGE, CDX_LEVEL};

    const KNIGHT: Reader = Reader {
        class: "jedi_knight",
        republic: true,
    };

    #[test]
    fn a_class_goes_by_its_record_or_its_save_name() {
        assert_eq!(Reader::new("jedi_knight", true), Some(KNIGHT));
        assert_eq!(Reader::new("spy", false), Reader::new("agent", false));
        assert_eq!(Reader::new("sentinel", true), None);
    }

    fn fl(id: u64, value: Value) -> Field {
        Field { id, kind: 0, value }
    }

    fn record(fields: Vec<Field>) -> Fields {
        Fields {
            header_ids: vec![],
            class: 0,
            fields,
        }
    }

    fn strings(name: i64, text: i64) -> Field {
        let string = |id| Value::Object(vec![fl(STRING_ID, Value::Int(id))]);
        fl(
            STRINGS,
            Value::Map(vec![
                (Value::Int(TEXT), string(text)),
                (Value::Int(NAME), string(name)),
            ]),
        )
    }

    fn for_class(id: u64) -> Field {
        fl(
            CLASSES,
            Value::Map(vec![(Value::Ref(id), Value::Bool(true))]),
        )
    }

    fn catalog() -> Catalog {
        let records = [
            (
                "cdx.planets.tython",
                record(vec![
                    strings(1, 2),
                    fl(CDX_LEVEL, Value::Int(1)),
                    fl(CDX_IMAGE, Value::Str("cdx.planets.tython_big".into())),
                ]),
            ),
            (
                "cdx.planets.coruscant",
                record(vec![fl(CDX_FACTION, Value::Int(REPUBLIC))]),
            ),
            (
                "cdx.planets.korriban",
                record(vec![fl(CDX_FACTION, Value::Int(EMPIRE))]),
            ),
            ("cdx.lore.knights", record(vec![for_class(7)])),
            ("cdx.lore.troopers", record(vec![for_class(8)])),
            ("cdx.lore.styles", record(vec![for_class(9)])),
            (
                "cdx.lore.unused",
                record(vec![fl(UNCOUNTED, Value::Bool(true))]),
            ),
            ("cdx.test.one", record(vec![])),
            ("cdx.stray", record(vec![])),
        ];
        let texts = HashMap::from([
            (1, "Tython".to_string()),
            (2, "Birthplace of the Jedi.".to_string()),
        ]);
        let classes = HashMap::from([
            (7, "class.pc.jedi_knight".to_string()),
            (8, "class.pc.trooper".to_string()),
            (9, "class.pc.advanced.sentinel".to_string()),
        ]);
        Catalog::from_records(records.iter().map(|(n, f)| (*n, f)), &texts, &classes)
    }

    #[test]
    fn experience_follows_the_entrys_level() {
        assert_eq!(
            [1, 2, 3, 4, 5, 58].map(experience),
            [90, 220, 355, 505, 655, 8_605]
        );
        assert_eq!([0, -1, i64::MIN].map(experience), [0, 0, 0]);
        assert_eq!(experience(i64::MAX), u32::MAX);
    }

    #[test]
    fn an_entry_is_found_once_and_new_until_read() {
        let mut found = Found::default();
        assert!(found.add("cdx.Planets.Tython "));
        assert!(!found.add("cdx.planets.tython"));
        assert!(!found.add(" "));
        assert_eq!(found.len(), 1);
        assert!(found.is_unread("cdx.planets.tython"));
        assert!(found.read("cdx.planets.tython"));
        assert!(!found.read("cdx.planets.tython"));
        assert!(!found.read("cdx.planets.hoth"));
        assert!(found.has("cdx.planets.tython"));
        // Being granted again does not make it new again.
        assert!(!found.add("cdx.planets.tython"));
        assert!(!found.is_unread("cdx.planets.tython"));
    }

    #[test]
    fn what_was_found_survives_saving() {
        let mut found = Found::default();
        found.add("cdx.planets.tython");
        found.add("cdx.lore.knights");
        found.read("cdx.planets.tython");
        let text = found.to_text();
        assert_eq!(text, "new cdx.lore.knights\nentry cdx.planets.tython\n");
        assert_eq!(Found::from_text(&text), found);
        assert_eq!(
            Found::from_text(
                "# note\nother cdx.a.b\nentry\nentry cdx.planets.tython\nnew cdx.lore.knights"
            ),
            found
        );
    }

    #[test]
    fn entries_have_the_games_own_title_text_and_picture() {
        let catalog = catalog();
        let tython = catalog.entry("cdx.planets.tython").expect("read");
        assert_eq!(tython.title, "Tython");
        assert_eq!(tython.text, "Birthplace of the Jedi.");
        assert_eq!(tython.image, "cdx.planets.tython_big");
        assert_eq!(tython.level, 1);
        assert_eq!(tython.category(), "cdx.planets");
        assert_eq!(catalog.by_id(tython.id), Some(tython));
        let plain = catalog.entry("cdx.lore.knights").expect("read");
        assert_eq!(plain.title, "Knights");
        assert_eq!(plain.image, "cdx.lore.knights");
        assert!(catalog.entry("cdx.test.one").is_none());
        assert!(catalog.entry("cdx.stray").is_none());
    }

    #[test]
    fn shows_what_was_found_and_counts_what_there_is_for_the_character() {
        let catalog = catalog();
        let mut found = Found::default();
        let seen = |found: &Found, who: &Reader| -> Vec<(String, usize, usize)> {
            catalog
                .categories(found, who, "")
                .iter()
                .map(|c| (c.title.clone(), c.found.len(), c.total))
                .collect()
        };
        // Not the trooper's, nor the one left out of the game's totals.
        assert_eq!(
            seen(&found, &KNIGHT),
            [("Lore".into(), 0, 2), ("Planets".into(), 0, 2)]
        );
        found.add("cdx.planets.tython");
        found.add("cdx.planets.korriban");
        found.add("cdx.gone.entry");
        // Korriban is the Empire's, but was found.
        assert_eq!(
            seen(&found, &KNIGHT),
            [("Lore".into(), 0, 2), ("Planets".into(), 2, 3)]
        );
        let trooper = Reader::new("trooper", true).expect("a story class");
        assert_eq!(seen(&Found::default(), &trooper)[0], ("Lore".into(), 0, 2));
    }

    #[test]
    fn the_area_the_player_is_in_comes_first() {
        let catalog = catalog();
        let mut found = Found::default();
        for name in ["cdx.planets.tython", "cdx.planets.coruscant"] {
            found.add(name);
        }
        let planets = |area: &str| {
            catalog
                .categories(&found, &KNIGHT, area)
                .into_iter()
                .find(|c| c.name == "cdx.planets")
                .map(|c| c.found.iter().map(|e| e.title.clone()).collect::<Vec<_>>())
        };
        assert_eq!(planets(""), Some(vec!["Coruscant".into(), "Tython".into()]));
        assert_eq!(
            planets("Tython"),
            Some(vec!["Tython".into(), "Coruscant".into()])
        );
    }
}
