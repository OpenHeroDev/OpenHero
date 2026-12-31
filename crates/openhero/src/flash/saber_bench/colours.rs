//! The blade colours of the install's own color crystals, each with the icon
//! of a crystal that has it.
//!
//! A crystal names a row of the game's table of item colours, and that row
//! names the gradient a blade is drawn with. Two crystals have the same colour
//! when their gradients are the same. Some 1,300 records and the names of all
//! items are read for this, so a worker does it once, when the workbench is
//! first opened.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use bevy::prelude::*;
use bevy::tasks::{AsyncComputeTaskPool, Task, block_on, poll_once};
use fmt_swtor::gom::known::ItemRecord;
use fmt_swtor::gom::outfits::{AppColorsTable, item_color_bit_index, item_enhancement_type};
use fmt_swtor::stb;
use saber_parts::blade::{self, Colour};
use swtor_world::catalog::PrototypeCatalog;
use tor_vfs::Install;

/// What every color crystal's record name starts with.
const CRYSTALS: &str = "itm.mod.color_crystal.";
/// The kind of modification that a color crystal is.
const COLOR_CRYSTAL: i64 = -8_643_996_337_002_403_560;

/// A color crystal of the install.
#[derive(Debug, Clone)]
struct Crystal {
    /// Its record's name.
    record: String,
    name: String,
    icon: String,
    /// Its row in the table of item colours, counted from 1.
    row: i64,
    hue: String,
}

/// One colour, with a crystal that has it.
#[derive(Debug, Clone, PartialEq)]
struct Found {
    hue: String,
    name: String,
    icon: String,
}

/// A blade's colours from the edge of its glow to its middle.
pub(super) type Strip = [[f32; 3]; 4];

/// The colours to pick from, their gradients, and the icons of those that
/// have one.
struct Read {
    colours: Arc<[&'static Colour]>,
    strips: Vec<Strip>,
    icons: Vec<Option<Image>>,
}

/// The colours the workbench offers. Until they are read, and without an
/// install, it has the twelve of [`blade::COLOURS`].
#[derive(Default)]
pub(super) struct Colours {
    reading: Option<Task<Option<Read>>>,
    asked: bool,
    known: Option<Arc<[&'static Colour]>>,
    strips: Vec<Strip>,
    icons: Vec<Option<Handle<Image>>>,
}

impl Colours {
    /// Starts reading them, unless that was done before.
    pub fn ask(&mut self, install: &Arc<Install>, catalog: &Arc<PrototypeCatalog>) {
        if !std::mem::replace(&mut self.asked, true) {
            let (install, catalog) = (install.clone(), catalog.clone());
            let task = async move { read(&install, &catalog) };
            self.reading = Some(AsyncComputeTaskPool::get().spawn(task));
        }
    }

    /// Takes what the worker has read. `true` when it is done just now.
    pub fn arrived(&mut self, images: &mut Assets<Image>) -> bool {
        let Some(read) = self.reading.as_mut().and_then(|t| block_on(poll_once(t))) else {
            return false;
        };
        self.reading = None;
        let Some(read) = read else {
            warn!("saber workbench: the install's color crystals cannot be read");
            return false;
        };
        self.icons = read
            .icons
            .into_iter()
            .map(|icon| icon.map(|image| images.add(image)))
            .collect();
        self.strips = read.strips;
        self.known = Some(read.colours);
        true
    }

    /// The colours, once they are read.
    pub fn known(&self) -> Option<&Arc<[&'static Colour]>> {
        self.known.as_ref()
    }

    /// How `colour`, at this place, looks across a blade.
    pub fn strip(&self, i: usize, colour: &Colour) -> Strip {
        self.strips.get(i).copied().unwrap_or_else(|| {
            let middle = if colour.dark { [0.0; 3] } else { [1.0; 3] };
            [colour.glow, colour.glow, middle, middle]
        })
    }

    /// The crystal's icon of the colour at this place, if it has one.
    pub fn icon(&self, i: usize) -> Option<&Handle<Image>> {
        self.icons.get(i)?.as_ref()
    }
}

fn read(install: &Install, catalog: &PrototypeCatalog) -> Option<Read> {
    let found = pick(&crystals(install, catalog)?);
    let hues = viewer_bodies::fx::hue_table(install);
    let mut colours = Vec::new();
    let mut strips = Vec::new();
    let mut icons = Vec::new();
    // Many colours share an icon.
    let mut loaded: HashMap<String, Option<Image>> = HashMap::new();
    for Found { hue, name, icon } in found {
        // A blade in a colour without a gradient would be white.
        let Some(curve) = hues.get(&hue) else {
            continue;
        };
        let glow = swtor_combat_data::fx_hue::gradient_light_rgb(curve);
        let strip = [0.0, 0.35, 0.7, 1.0].map(|at| {
            let [r, g, b, _] = curve.sample(at);
            [r, g, b].map(|c| c.clamp(0.0, 1.0))
        });
        let dark = strip[3].into_iter().fold(0.0, f32::max) < 0.25;
        colours.push(blade::offer(&hue, &name, bright(glow), dark));
        strips.push(strip);
        let image = loaded
            .entry(icon)
            .or_insert_with_key(|icon| crate::flash::wardrobe_ui::load_icon(install, icon));
        icons.push(image.clone());
    }
    (!colours.is_empty()).then(|| Read {
        colours: colours.into(),
        strips,
        icons,
    })
}

/// A gradient's glow as strong as a screen can show it.
fn bright(glow: [f32; 3]) -> [f32; 3] {
    let most = glow.into_iter().fold(0.0, f32::max);
    if most > 0.0 {
        glow.map(|c| (c / most).clamp(0.0, 1.0))
    } else {
        glow
    }
}

/// All color crystals of the install, by record name.
fn crystals(install: &Install, catalog: &PrototypeCatalog) -> Option<Vec<Crystal>> {
    let table = catalog
        .fields_by_name(install, "itmAppearanceColorsPrototype")
        .ok()?;
    let table = AppColorsTable::from_fields(&table).defs;
    let mut out = Vec::new();
    let mut texts = HashSet::new();
    for (_, record, fields) in catalog.records_starting_with(install, CRYSTALS) {
        if item_enhancement_type(&fields) != Some(COLOR_CRYSTAL) {
            continue;
        }
        let hue = item_color_bit_index(&fields).and_then(|row| {
            let def = table.get(usize::try_from(row).ok()?.checked_sub(1)?)?;
            Some((row, def.weapon_color.clone().filter(|h| !h.is_empty())?))
        });
        let Some((row, hue)) = hue else { continue };
        let item = ItemRecord::from_fields(&fields);
        let text = item
            .name_encoded
            .as_deref()
            .and_then(stb::parse_ref)
            .map(|(_, id)| line(id));
        texts.extend(text);
        let crystal = Crystal {
            record,
            name: String::new(),
            icon: item.icon.unwrap_or_default(),
            row,
            hue: hue.to_ascii_uppercase(),
        };
        out.push((crystal, text));
    }
    let file = install
        .read(&stb::path("en-us", "itm"))
        .and_then(Result::ok);
    let names: HashMap<u64, &str> = file
        .as_deref()
        .and_then(|file| stb::read_where(file, |id| texts.contains(&line(id))).ok())
        .unwrap_or_default()
        .into_iter()
        // The other lines of an item are its description and the like.
        .filter(|entry| entry.id & 0xffff_ffff == 0)
        .map(|entry| (line(entry.id), entry.text))
        .collect();
    let mut out: Vec<Crystal> = out
        .into_iter()
        .map(|(crystal, text)| {
            let name = text.and_then(|id| names.get(&id));
            Crystal {
                name: name.map_or_else(String::new, |n| n.to_string()),
                ..crystal
            }
        })
        .collect();
    out.sort_by(|a, b| a.record.cmp(&b.record));
    Some(out)
}

/// Which item's texts an id is of: its upper half.
fn line(id: u64) -> u64 {
    if id >> 32 == 0 { id } else { id >> 32 }
}

/// The letters and digits of a name, to compare two by.
fn letters(name: &str) -> String {
    name.chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

/// The part of a crystal's record name that says its colour.
fn colour_word(record: &str) -> &str {
    let mut parts = record.split('.').skip(4);
    match parts.next() {
        Some("base") => parts.next().unwrap_or_default(),
        word => word.unwrap_or_default(),
    }
}

/// The value there is most of, and the first in the alphabet among those.
fn most<'a>(of: impl Iterator<Item = &'a str>) -> &'a str {
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for value in of {
        *counts.entry(value).or_default() += 1;
    }
    let best = counts.values().copied().max().unwrap_or(0);
    let first = counts.into_iter().find(|(_, n)| *n == best);
    first.map_or("", |(value, _)| value)
}

/// Every colour once, in the order of the game's table. Each has the icon and
/// the name that most of its crystals have. `crystals` are sorted by record.
fn pick(crystals: &[Crystal]) -> Vec<Found> {
    let mut of_hue: BTreeMap<&str, (i64, Vec<&Crystal>)> = BTreeMap::new();
    for crystal in crystals {
        let (row, all) = of_hue
            .entry(crystal.hue.as_str())
            .or_insert((crystal.row, Vec::new()));
        *row = (*row).min(crystal.row);
        all.push(crystal);
    }
    // A word that crystals of many colours have, such as "Eviscerating", does
    // not name a colour.
    let mut hues_of_word: HashMap<&str, HashSet<&str>> = HashMap::new();
    for crystal in crystals {
        for word in crystal.name.split_whitespace() {
            hues_of_word.entry(word).or_default().insert(&crystal.hue);
        }
    }
    let count = of_hue.len();
    let common = |word: &str| {
        let hues = hues_of_word.get(word).map_or(0, HashSet::len);
        [
            "Crystal",
            "Advanced",
            "SE",
            "Replica",
            "Mastercraft",
            "[Legacy]",
        ]
        .contains(&word)
            || (count > 3 && hues * 3 > count)
    };
    let mut rows: Vec<_> = of_hue.into_iter().collect();
    rows.sort_by_key(|(hue, (row, _))| (*row, *hue));
    let mut taken = HashSet::new();
    let mut out = Vec::new();
    for (hue, (_, all)) in rows {
        // A few crystals have the colour of another one's name. The ones that
        // are named after this colour go first, else the largest group.
        let mut groups: BTreeMap<&str, Vec<&Crystal>> = BTreeMap::new();
        for crystal in all {
            let group = groups.entry(colour_word(&crystal.record)).or_default();
            group.push(crystal);
        }
        let own = groups
            .into_iter()
            .min_by_key(|(word, of)| {
                let named = letters(word) == letters(hue);
                (!named, std::cmp::Reverse(of.len()), *word)
            })
            .map_or_else(Vec::new, |(_, of)| of);
        let shared = |word: &str| {
            let with = own
                .iter()
                .filter(|c| c.name.split_whitespace().any(|w| w == word));
            with.count() * 2 > own.len()
        };
        let words: Vec<&str> = own
            .first()
            .map_or("", |c| c.name.as_str())
            .split_whitespace()
            .filter(|word| shared(word) && !common(word))
            .collect();
        let mut name = words.join(" ");
        if name.is_empty() || taken.contains(&letters(&name)) {
            name = blade::readable(hue);
        }
        taken.insert(letters(&name));
        out.push(Found {
            hue: hue.to_string(),
            name,
            icon: most(own.iter().map(|c| c.icon.as_str())).to_string(),
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn crystal(word: &str, tier: &str, name: &str, icon: &str, row: i64, hue: &str) -> Crystal {
        Crystal {
            record: format!("{CRYSTALS}quality.{word}.{tier}"),
            name: name.into(),
            icon: icon.into(),
            row,
            hue: hue.into(),
        }
    }

    #[test]
    fn each_colour_is_listed_once_with_a_crystals_icon() {
        let mut all = vec![
            crystal(
                "red",
                "a",
                "Advanced Red Lethal Crystal",
                "red_icon",
                2,
                "RED",
            ),
            crystal(
                "red",
                "b",
                "Advanced Red Savage Crystal",
                "red_icon",
                2,
                "RED",
            ),
            // A crystal named after another colour does not name this one.
            crystal("azure", "a", "Azure Crystal", "azure_icon", 2, "RED"),
            crystal(
                "black_red",
                "a",
                "Black-Red Lethal Crystal",
                "dark_icon",
                9,
                "BLK_RED",
            ),
            crystal(
                "blue",
                "a",
                "Advanced Blue Lethal Crystal",
                "blue_icon",
                1,
                "BLUE",
            ),
            crystal(
                "green",
                "a",
                "Green Lethal Crystal",
                "green_icon",
                5,
                "GREEN",
            ),
            // The same name again, in another colour.
            crystal(
                "razer",
                "a",
                "Green Lethal Crystal",
                "green_icon",
                7,
                "RAZER_GREEN",
            ),
        ];
        all.sort_by(|a, b| a.record.cmp(&b.record));
        let found = pick(&all);
        let list: Vec<_> = found
            .iter()
            .map(|f| (f.hue.as_str(), f.name.as_str(), f.icon.as_str()))
            .collect();
        assert_eq!(
            list,
            [
                ("BLUE", "Blue", "blue_icon"),
                ("RED", "Red", "red_icon"),
                ("GREEN", "Green", "green_icon"),
                ("RAZER_GREEN", "Razer Green", "green_icon"),
                ("BLK_RED", "Black-Red", "dark_icon"),
            ]
        );
    }

    #[test]
    fn the_colours_are_read_on_a_worker_once() {
        let mut colours = Colours::default();
        let mut images = Assets::default();
        assert!(!colours.arrived(&mut images) && colours.known().is_none());
        AsyncComputeTaskPool::get_or_init(Default::default);
        let red = blade::find("red").unwrap();
        let read = Read {
            colours: vec![red].into(),
            strips: vec![[[0.5, 0.0, 0.0]; 4]],
            icons: vec![Some(Image::default())],
        };
        colours.asked = true;
        colours.reading = Some(AsyncComputeTaskPool::get().spawn(async move { Some(read) }));
        let end = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !colours.arrived(&mut images) {
            assert!(std::time::Instant::now() < end, "the worker never answered");
            std::thread::yield_now();
        }
        assert_eq!(colours.known().unwrap().len(), 1);
        assert!(colours.icon(0).is_some() && colours.icon(1).is_none());
        assert_eq!(colours.strip(0, red)[3], [0.5, 0.0, 0.0]);
        // One that was not read has the colour the workbench knows it by.
        assert_eq!(colours.strip(1, red)[0], red.glow);
        assert!(!colours.arrived(&mut images));
    }

    /// Reads the list from a real install, as the window does.
    #[test]
    fn every_crystal_colour_of_the_install_is_offered() {
        let Some(root) = Install::find() else {
            return;
        };
        let install = Install::open(&root).expect("open the install");
        let catalog = PrototypeCatalog::new(&install);
        let all = crystals(&install, &catalog).expect("the crystals");
        let found = pick(&all);
        let read = read(&install, &catalog).expect("the colours");
        println!("{} crystals, {} colours", all.len(), read.colours.len());
        for (f, icon) in found.iter().zip(&read.icons) {
            let none = if icon.is_some() {
                ""
            } else {
                " (no such icon)"
            };
            println!("{} | {} | {}{none}", f.hue, f.name, f.icon);
        }
        assert!(all.len() > 1000 && all.iter().all(|c| !c.name.is_empty()));
        // The install has a gradient for every colour, and each is there once.
        assert_eq!(read.colours.len(), found.len());
        assert!(read.colours.len() > 100);
        let mut ids: Vec<_> = read.colours.iter().map(|c| c.id).collect();
        let mut names: Vec<_> = read.colours.iter().map(|c| letters(c.name)).collect();
        ids.sort();
        ids.dedup();
        names.sort();
        names.dedup();
        assert_eq!((ids.len(), names.len()), (found.len(), found.len()));
        // The twelve that older designs name are among them.
        for old in &blade::COLOURS {
            assert!(read.colours.contains(&old), "{}", old.id);
        }
        // A black middle is seen as one.
        for (hue, dark) in [("BLK_GREEN", true), ("BLK_PURPLE", true), ("COPPER", false)] {
            let of = read.colours.iter().find(|c| c.hue == hue).expect(hue);
            assert_eq!(of.dark, dark, "{hue}");
        }
        // One crystal names an icon the install does not have.
        let missing = read.icons.iter().filter(|i| i.is_none()).count();
        assert!(missing <= 2, "{missing} icons are missing");
        for (hue, name) in [("BLK_RED", "Black-Red"), ("LTBLUE", "Cyan"), ("RED", "Red")] {
            let of = found.iter().find(|f| f.hue == hue).expect(hue);
            assert_eq!(of.name, name);
        }
    }
}
