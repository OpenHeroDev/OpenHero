//! The codex of the character being played: what area scripts grant is kept
//! in their save folder (`codex.txt`), pays its experience once, and shows in
//! the Codex window.

use std::sync::{Arc, Mutex};

use bevy::prelude::*;
use bevy::tasks::{AsyncComputeTaskPool, Task, block_on, poll_once};
use flash_hud::panels::{CodexCategoryEntry, CodexEntry};
use swtor_world::codex::{Catalog, Entry, Found, Reader, experience};
use swtor_world::save;

use super::Overlay;
use crate::Game;

/// The sound of a new entry (`GUI_INTERFACE_SOUND_CODEXDISCOVERY`).
const FOUND_SOUND: &str = "play_gui_interface_codexdiscovery";

/// What scripts and save slots ask for between two frames.
#[derive(Default)]
struct Asked {
    grants: Vec<String>,
    reload: bool,
}

static ASKED: Mutex<Asked> = Mutex::new(Asked {
    grants: Vec::new(),
    reload: false,
});

/// Gives the character being played an entry, by its record's name.
pub(super) fn grant(name: String) {
    if let Ok(mut asked) = ASKED.lock() {
        asked.grants.push(name);
    }
}

/// Reads the character's codex again, after a save slot replaced it. Grants
/// from before the load are dropped.
pub(crate) fn reload() {
    if let Ok(mut asked) = ASKED.lock() {
        asked.grants.clear();
        asked.reload = true;
    }
}

fn take_asked() -> Asked {
    ASKED
        .lock()
        .map(|mut asked| std::mem::take(&mut *asked))
        .unwrap_or_default()
}

#[derive(Resource, Default)]
pub(crate) struct Codex {
    /// Every entry of the install, read once on a worker thread.
    catalog: Option<Arc<Catalog>>,
    reading: Option<Task<Catalog>>,
    /// Whose entries `found` holds, by save folder.
    character: Option<String>,
    found: Found,
    /// Granted, and waiting for the catalog and the experience tables.
    waiting: Vec<String>,
    /// The class and area the window's lists were last made for.
    shown_for: Option<(&'static str, String)>,
}

impl Codex {
    /// Takes the entries waiting to be granted that are the character's to
    /// find and that they do not have yet.
    fn take_new(&mut self, catalog: &Catalog) -> Vec<Entry> {
        let mut new: Vec<Entry> = Vec::new();
        for name in std::mem::take(&mut self.waiting) {
            let Some(entry) = catalog.entry(&name) else {
                warn!("codex: {name} is not an entry of the install");
                continue;
            };
            if self.found.add(&entry.name) {
                new.push(entry.clone());
            }
        }
        new
    }

    fn save(&self) {
        let (Some(dir), Some(character)) = (input::settings_dir(), self.character.as_deref())
        else {
            return;
        };
        if let Err(e) = save::save_codex(&dir, character, &self.found) {
            warn!("codex not saved: {e}");
        }
    }
}

/// Keeps the character's codex: whose it is, what they were granted, what
/// they opened, and the window's lists.
pub(super) fn run(
    mut codex: ResMut<Codex>,
    mut game: ResMut<Game>,
    mut index: ResMut<crate::QuestIndex>,
    overlay: Option<Res<Overlay>>,
    install: Option<Res<viewer::SharedInstall>>,
    catalog: Option<Res<viewer::SharedCatalog>>,
    area: Option<Res<viewer::AreaPlay>>,
) {
    let codex = &mut *codex;
    let asked = take_asked();
    let opened: Vec<u32> = flash_hud::panels::take_codex_opened();
    if crate::charselect::active() {
        // Read again once a character is played: this one may be deleted.
        codex.character = None;
        codex.waiting.clear();
        return;
    }
    let toon: Option<u32> = crate::story::current_toon();
    // Until their level is read, experience would go to the last character.
    if toon.is_some() && game.progress_toon != toon {
        if codex.character.take().is_some() {
            codex.waiting.clear();
        }
        codex.waiting.extend(asked.grants);
        return;
    }
    let character: String =
        toon.map_or_else(|| save::DEFAULT_CHAR_ID.to_string(), |id| id.to_string());
    if asked.reload || codex.character.as_ref() != Some(&character) {
        if codex.character.is_some() {
            codex.waiting.clear();
        }
        codex.found = input::settings_dir()
            .map(|dir| save::load_codex(&dir, &character))
            .unwrap_or_default();
        codex.character = Some(character);
        codex.shown_for = None;
    }
    codex.waiting.extend(asked.grants);

    let (Some(overlay), Some(install), Some(prototypes)) = (overlay, install, catalog) else {
        return;
    };
    let Some(entries) = codex.catalog.clone() else {
        let task = codex.reading.get_or_insert_with(|| {
            let install = install.0.clone();
            let prototypes = prototypes.0.clone();
            AsyncComputeTaskPool::get().spawn(async move { Catalog::load(&install, &prototypes) })
        });
        if let Some(read) = block_on(poll_once(task)) {
            codex.reading = None;
            codex.catalog = Some(Arc::new(read));
        }
        return;
    };

    // A run without missions has no experience tables to wait for.
    if !codex.waiting.is_empty() && (index.loaded().is_some() || index.pending.is_none()) {
        let new = codex.take_new(&entries);
        if !new.is_empty() {
            codex.save();
            codex.shown_for = None;
            crate::ui_sound::request(FOUND_SOUND);
        }
        for entry in &new {
            if let Some(missions) = index.loaded() {
                crate::experience::grant(
                    &mut game,
                    &missions.rewards,
                    experience(entry.level),
                    "codex entry",
                );
            }
            let line = format!("Codex Entry Unlocked: {}", entry.title);
            for (method, args) in super::sync::system_message_invokes(&line) {
                overlay.thread.invoke(method, args);
            }
            game.log.push(line);
        }
    }

    let mut read = false;
    for id in opened {
        if let Some(entry) = entries.by_id(id) {
            read |= codex.found.read(&entry.name);
        }
    }
    if read {
        codex.save();
    }

    let class: &'static str = super::inventory_ui::origin();
    let area_name: &str = area.as_deref().map_or("", |a| a.area.name.as_str());
    let up_to_date = codex
        .shown_for
        .as_ref()
        .is_some_and(|(c, a)| *c == class && a == area_name);
    if up_to_date && !read {
        return;
    }
    let republic = crate::charselect::class_info(class).republic;
    let Some(who) = Reader::new(class, republic) else {
        return;
    };
    let (categories, list) = window_lists(&entries, &codex.found, &who, area_name);
    overlay.thread.set_codex(categories, list);
    // The movie reads its lists again, which it need not do for an entry it
    // is just opening.
    if !up_to_date {
        overlay.thread.invoke("onCodexLoaded", Vec::new());
    }
    codex.shown_for = Some((class, area_name.to_string()));
}

/// The Codex window's categories, and the entries found in them.
fn window_lists(
    entries: &Catalog,
    found: &Found,
    who: &Reader,
    area: &str,
) -> (Vec<CodexCategoryEntry>, Vec<CodexEntry>) {
    let mut categories: Vec<CodexCategoryEntry> = Vec::new();
    let mut list: Vec<CodexEntry> = Vec::new();
    for category in entries.categories(found, who, area) {
        categories.push(CodexCategoryEntry {
            fqn: category.name.to_string(),
            name: category.title.clone(),
            unlocked: category.found.len() as u32,
            total: category.total as u32,
        });
        for entry in &category.found {
            list.push(CodexEntry {
                id: entry.id,
                category_fqn: category.name.to_string(),
                title: entry.title.clone(),
                body: entry.text.clone(),
                image: entry.image.clone(),
                unread: found.is_unread(&entry.name),
            });
        }
    }
    (categories, list)
}
