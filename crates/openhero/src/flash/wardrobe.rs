//! The looks the player has collected, shared by every character.
//!
//! A look is collected for good when any character carries or wears an item
//! that has it: loot, a purchase, a mission's reward, a claimed collection
//! piece and the starting gear all pass through the bag or the equipped
//! slots. [`outfitter::sync`](super::outfitter::sync) reports both whenever
//! they change. The list is `wardrobe.txt` in OpenHero's settings folder, one
//! [`Style::key`](swtor_world::wardrobe::Style::key) a line.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use bevy::prelude::*;
use swtor_world::wardrobe::{Hue, Style, Wardrobe, hues};

/// The store's name for a scanned wardrobe: a new number reads the install
/// again after the scan or its text changes.
const STORE_KIND: &str = "wardrobe-v2";

/// Everything the install offers, once a worker has read it.
pub(super) struct Styles {
    pub wardrobe: Wardrobe,
    pub hues: Vec<Hue>,
}

type Made = Arc<Mutex<Option<Styles>>>;

#[derive(Resource, Default)]
pub(crate) struct Collection {
    pub(super) styles: Option<Arc<Styles>>,
    working: Option<Made>,
    /// The keys of the looks collected.
    unlocked: BTreeSet<String>,
    /// Item records seen before the styles were read.
    waiting: BTreeSet<String>,
    /// Counts the changes to `unlocked`.
    pub(super) changes: u64,
    /// Where `unlocked` is kept; none until it is read, and none when it
    /// could not be, so a file that cannot be read is never written over.
    file: Option<PathBuf>,
}

fn collection_path() -> Option<PathBuf> {
    Some(input::settings_dir()?.join("wardrobe.txt"))
}

fn read_keys(text: &str) -> BTreeSet<String> {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(str::to_string)
        .collect()
}

fn write_keys(path: &Path, keys: &BTreeSet<String>) -> std::io::Result<()> {
    let mut text = String::from("# OpenHero: the wardrobe looks collected by every character.\n");
    for key in keys {
        text += key;
        text.push('\n');
    }
    store::write_atomically(path, text.as_bytes())
}

/// Reads the styles from the store, or from the install the first time and
/// after a game update.
pub(super) fn read_styles(install: &tor_vfs::Install) -> Styles {
    let started = std::time::Instant::now();
    let store = store::Store::open();
    let key = store::Key::of(STORE_KIND, &[install.manifest().as_bytes()]);
    let kept = store
        .as_ref()
        .and_then(|s| s.get(STORE_KIND, &key))
        .and_then(|b| Wardrobe::from_text(std::str::from_utf8(&b).ok()?));
    let from = if kept.is_some() { "store" } else { "install" };
    let wardrobe = kept.unwrap_or_else(|| {
        let made = Wardrobe::scan(install);
        if let Some(store) = &store
            && let Err(e) = store.put(STORE_KIND, &key, made.to_text().as_bytes())
        {
            warn!("wardrobe: not stored: {e}");
        }
        made
    });
    let hues = hues(install);
    info!(
        "wardrobe: {} looks and {} hues read from the {from} in {} ms ({} items have no name or look)",
        wardrobe.styles.len(),
        hues.len(),
        started.elapsed().as_millis(),
        wardrobe.left_out
    );
    Styles { wardrobe, hues }
}

impl Collection {
    /// Starts reading the styles, and takes them in once they are read.
    pub(super) fn drive(&mut self, install: &Arc<tor_vfs::Install>) {
        if self.styles.is_some() {
            return;
        }
        let Some(working) = &self.working else {
            self.open(collection_path());
            let made = Made::default();
            self.working = Some(made.clone());
            let install = install.clone();
            let spawned = std::thread::Builder::new()
                .name("wardrobe".into())
                .spawn(move || {
                    let styles = read_styles(&install);
                    if let Ok(mut slot) = made.lock() {
                        *slot = Some(styles);
                    }
                });
            if let Err(e) = spawned {
                warn!("wardrobe: no worker: {e}");
            }
            return;
        };
        let Some(styles) = working.lock().ok().and_then(|mut m| m.take()) else {
            return;
        };
        self.take_in(styles);
    }

    /// Reads the looks collected so far.
    fn open(&mut self, path: Option<PathBuf>) {
        let Some(path) = path else { return };
        match std::fs::read_to_string(&path) {
            Ok(text) => self.unlocked = read_keys(&text),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => {
                warn!("wardrobe: {}: {e}; new looks are not kept", path.display());
                return;
            }
        }
        self.file = Some(path);
    }

    fn take_in(&mut self, styles: Styles) {
        self.styles = Some(Arc::new(styles));
        self.working = None;
        self.changes += 1;
        let waiting = std::mem::take(&mut self.waiting);
        self.collect(waiting.iter().map(String::as_str));
    }

    /// Collects the looks of the item records in `records`.
    pub(super) fn collect<'a>(&mut self, records: impl Iterator<Item = &'a str>) {
        let Some(styles) = self.styles.clone() else {
            self.waiting.extend(records.map(str::to_string));
            return;
        };
        let mut new = false;
        for style in records.flat_map(|r| styles.wardrobe.styles_of(r)) {
            if self.unlocked.insert(style.key.clone()) {
                let name = style.sources.first().map_or("", |s| s.name.as_str());
                info!("wardrobe: collected {name} ({})", style.key);
                new = true;
            }
        }
        if !new {
            return;
        }
        self.changes += 1;
        if let Some(path) = &self.file
            && let Err(e) = write_keys(path, &self.unlocked)
        {
            warn!("wardrobe: {}: {e}", path.display());
        }
    }

    /// Whether the player can wear `style`. An addon's items are in no
    /// vendor's stock or loot, so their looks are there from the start.
    pub(super) fn has(&self, style: &Style) -> bool {
        self.unlocked.contains(&style.key)
            || style
                .sources
                .iter()
                .any(|s| s.record.starts_with(tor_vfs::items::PREFIX))
    }
}

/// Reads the styles once a character's gear is in their bag, clear of the
/// area's own loading.
pub(super) fn drive(
    mut collection: ResMut<Collection>,
    inventory: Res<super::inventory_ui::PlayerInventory>,
    install: Option<Res<viewer::SharedInstall>>,
) {
    if collection.styles.is_none()
        && inventory.seeded_key().is_some()
        && let Some(install) = install
    {
        collection.drive(&install.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn styles() -> Styles {
        // Two looks; `itm.a` gives the first, `itm.b` both.
        let hash = |r: &str| tor_vfs::hash::game_path_hash(r);
        let text = format!(
            "left_out\t0\nstyle\t64\tchest:1\nfrom\t1\t2\t\t\titm.a\ticon\tRobe\n\
             style\t64\tchest:2\nfrom\t2\t2\t\t\titm.b\ticon\tVest\n\
             item\t{:x}\t0\nitem\t{:x}\t0,1\nend\n",
            hash("itm.a"),
            hash("itm.b")
        );
        Styles {
            wardrobe: Wardrobe::from_text(&text).unwrap(),
            hues: vec![],
        }
    }

    #[test]
    fn an_addons_looks_need_no_collecting() {
        let text = "left_out\t0\nstyle\t64\tchest:1\nfrom\t1\t2\t\t\titm.addon.set.robe\ticon\tRobe\nend\n";
        let wardrobe = Wardrobe::from_text(text).unwrap();
        assert!(Collection::default().has(&wardrobe.styles[0]));
    }

    #[test]
    fn looks_are_collected_once_and_shared_by_the_file() {
        let dir = std::env::temp_dir().join(format!("openhero-wardrobe-{}", std::process::id()));
        let path = dir.join("wardrobe.txt");
        let mut one = Collection::default();
        one.open(Some(path.clone()));
        // An item seen before the styles are read is collected after.
        one.collect(["itm.a", "itm.unknown"].into_iter());
        assert!(!path.exists());
        one.take_in(styles());
        let all = one.styles.clone().unwrap();
        assert!(one.has(&all.wardrobe.styles[0]));
        assert!(!one.has(&all.wardrobe.styles[1]));
        let changes = one.changes;
        one.collect(["itm.a"].into_iter());
        assert_eq!(one.changes, changes);
        // Another character reads the same file.
        let mut two = Collection::default();
        two.open(Some(path.clone()));
        assert!(two.has(&all.wardrobe.styles[0]));
        two.take_in(styles());
        two.collect(["itm.b"].into_iter());
        assert_eq!(read_keys(&std::fs::read_to_string(&path).unwrap()).len(), 2);
        // A file that cannot be read is not written over.
        std::fs::write(&path, [0xff, 0xfe]).unwrap();
        let mut three = Collection::default();
        three.open(Some(path.clone()));
        three.take_in(styles());
        three.collect(["itm.a"].into_iter());
        assert_eq!(std::fs::read(&path).unwrap(), [0xff, 0xfe]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
