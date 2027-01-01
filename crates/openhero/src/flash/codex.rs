//! The codex of the character being played: what area scripts, defeated
//! enemies and the NPCs they talk to grant is kept in their save folder
//! (`codex.txt`), pays its experience once, and shows in the Codex window.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use bevy::prelude::*;
use bevy::tasks::{AsyncComputeTaskPool, Task, block_on, poll_once};
use flash_hud::panels::{CodexCategoryEntry, CodexEntry};
use swtor_world::codex::{Catalog, Entry, Found, Reader, experience};
use swtor_world::save;

use super::Overlay;
use super::vendor::VendorSession;
use crate::Game;

/// The sound of a new entry (`GUI_INTERFACE_SOUND_CODEXDISCOVERY`).
const FOUND_SOUND: &str = "play_gui_interface_codexdiscovery";

/// How long to wait before a codex that could not be read is tried again.
const TRY_AGAIN: Duration = Duration::from_secs(5);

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
pub(crate) fn grant(name: String) {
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
    /// The entries of those met in the open scene, and the scene's number.
    /// They are granted once it is over, unless the player leaves it.
    met: Option<(u64, Vec<String>)>,
    /// Entries were opened while a scene held saving back.
    unsaved: bool,
    /// The class and area the window's lists were last made for.
    shown_for: Option<(&'static str, String)>,
    /// The talk or trade whose NPC's entry was already looked up.
    greeted: Option<Greeting>,
    /// The character's file could not be read, and is tried again then. No
    /// entry is given meanwhile, because saving would write over the file.
    unreadable: Option<Instant>,
}

/// A conversation or a trade the player has open.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Greeting {
    /// The conversation, and the NPC's name.
    Talk(String, String),
    /// The vendor's spawner.
    Trade(String),
}

impl Greeting {
    fn open(game: &Game, vendor: Option<&VendorSession>) -> Option<Self> {
        if let Some(talk) = &game.talk {
            return Some(Self::Talk(talk.name.clone(), talk.npc.clone()?));
        }
        vendor
            .filter(|v| v.open)
            .map(|v| Self::Trade(v.vendor_record.clone()))
    }

    /// The spawner of the NPC greeted. Of several with one name it is the one
    /// nearest to the player.
    fn spawner(&self, game: &Game) -> Option<String> {
        let name = match self {
            Self::Trade(spawner) => return Some(spawner.clone()),
            Self::Talk(_, name) => name,
        };
        let at = game.world.unit(crate::PLAYER)?.position;
        game.npcs
            .iter()
            .filter(|n| !n.phased_out && n.name == *name)
            .min_by_key(|n| {
                (0..3)
                    .map(|i| (i64::from(n.position[i]) - i64::from(at[i])).pow(2))
                    .sum::<i64>()
            })
            .map(|n| n.record.clone())
    }
}

impl Codex {
    /// Whether the character could still be given the entry called `name`.
    pub(crate) fn lacks(&self, name: &str) -> bool {
        self.character.is_some()
            && !self.found.has(name)
            && self
                .catalog
                .as_ref()
                .is_some_and(|catalog| catalog.entry(name).is_some())
    }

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
#[allow(clippy::too_many_arguments)]
pub(super) fn run(
    mut codex: ResMut<Codex>,
    mut game: ResMut<Game>,
    mut index: ResMut<crate::QuestIndex>,
    overlay: Option<Res<Overlay>>,
    install: Option<Res<viewer::SharedInstall>>,
    catalog: Option<Res<viewer::SharedCatalog>>,
    area: Option<Res<viewer::AreaPlay>>,
    vendor: Option<Res<VendorSession>>,
) {
    let codex = &mut *codex;
    let asked = take_asked();
    let opened: Vec<u32> = flash_hud::panels::take_codex_opened();
    if crate::charselect::active() {
        if std::mem::take(&mut codex.unsaved) {
            codex.save();
        }
        codex.met = None;
        // Read again once a character is played: this one may be deleted.
        codex.character = None;
        codex.waiting.clear();
        codex.greeted = None;
        codex.unreadable = None;
        crate::armory::take_greeted_npcs();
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
        codex.character = None;
        if codex.unreadable.is_some_and(|until| Instant::now() < until) {
            codex.waiting.extend(asked.grants);
            return;
        }
        let read = input::settings_dir().map_or_else(
            || Ok(Found::default()),
            |dir| save::load_codex(&dir, &character),
        );
        codex.shown_for = None;
        match read {
            Ok(found) => {
                codex.found = found;
                codex.character = Some(character);
                codex.unreadable = None;
            }
            Err(e) => {
                if codex.unreadable.is_none() {
                    warn!("codex: the file of {character} cannot be read: {e}");
                    if let Some(overlay) = &overlay {
                        // Not the codex of the character before.
                        overlay.thread.set_codex(Vec::new(), Vec::new());
                    }
                    game.log.push(
                        "Your codex could not be read. OpenHero leaves the file as it is and \
                         tries again every few seconds."
                            .into(),
                    );
                }
                codex.unreadable = Some(Instant::now() + TRY_AGAIN);
                codex.found = Found::default();
                codex.waiting.extend(asked.grants);
                return;
            }
        }
    }
    codex.waiting.extend(asked.grants);

    let (Some(overlay), Some(install), Some(prototypes)) = (overlay, install, catalog) else {
        return;
    };
    // Trainers carry entries too, and nobody defeats them.
    let mut greeted = crate::armory::take_greeted_npcs();
    let greeting = Greeting::open(&game, vendor.as_deref());
    if codex.greeted != greeting {
        greeted.extend(greeting.as_ref().and_then(|g| g.spawner(&game)));
        codex.greeted = greeting;
    }
    let scene = game.scene.open();
    if let Some((of, met)) = codex.met.take_if(|(of, _)| scene != Some(*of))
        && game.scene.cancelled().is_none_or(|left| left.from != of)
    {
        codex.waiting.extend(met);
    }
    for spawner in greeted {
        let entries = prototypes.0.codex_of_spawner(&install.0, &spawner);
        match scene {
            Some(scene) => {
                let (_, met) = codex.met.get_or_insert_with(|| (scene, Vec::new()));
                met.extend(entries);
            }
            None => codex.waiting.extend(entries),
        }
    }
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
    let held = game.saves_held();
    if !held && !codex.waiting.is_empty() && (index.loaded().is_some() || index.pending.is_none()) {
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
    codex.unsaved |= read;
    if !held && std::mem::take(&mut codex.unsaved) {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::armory::{FoeExtra, remember_foe_extra};

    /// The entry is given even where the foe gives no experience, and before
    /// the missions and their tables are read. The player is in combat then.
    #[test]
    fn a_defeated_foe_gives_its_codex_entry() {
        const FOE: play::EntityId = play::EntityId(78);
        const ENTRY: &str = "cdx.test.npc.defeated";
        remember_foe_extra(
            "npc.test.codex.carrier",
            FoeExtra {
                no_experience: true,
                codex: Some(ENTRY.into()),
                ..Default::default()
            },
        );
        let mut g = crate::new_game(false);
        if let Some(me) = g.world.units.iter_mut().find(|u| u.id == crate::PLAYER) {
            me.in_combat = true;
        }
        g.foe_records.insert(FOE, "npc.test.codex.carrier".into());
        crate::experience::grant_for_kill(&mut g, &mut crate::QuestIndex::default(), FOE);
        assert!(take_asked().grants.iter().any(|name| name == ENTRY));
    }

    /// Defeating the same kind of foe again gives nothing new.
    #[test]
    fn an_entry_is_found_once() {
        let mut found = Found::default();
        assert!(found.add("cdx.species.killik"));
        assert!(!found.add("cdx.species.killik"));
    }

    #[test]
    fn a_greeting_finds_the_npc_talked_to() {
        let mut g = crate::new_game(false);
        let at = g.world.unit(crate::PLAYER).expect("player").position;
        let npc = |record: &str, name: &str, away: i32, phased_out| viewer::Npc {
            name: name.into(),
            record: record.into(),
            position: [at[0] + away, at[1], at[2]],
            conversation: None,
            screen_name: None,
            phased_out,
            vendor_packages: vec![],
            vendor_repair: false,
            encounter: None,
            stands: None,
        };
        g.npcs = vec![
            npc("spn.far", "trainer", 900, false),
            npc("spn.near", "trainer", 200, false),
            npc("spn.hidden", "trainer", 50, true),
            npc("spn.other", "guard", 10, false),
        ];
        let talk = Greeting::Talk("cnv.test".into(), "trainer".into());
        assert_eq!(talk.spawner(&g).as_deref(), Some("spn.near"));
        let trade = Greeting::Trade("spn.shop".into());
        assert_eq!(trade.spawner(&g).as_deref(), Some("spn.shop"));

        let mut shop = VendorSession::default();
        assert_eq!(Greeting::open(&g, Some(&shop)), None);
        shop.open = true;
        shop.vendor_record = "spn.shop".into();
        assert_eq!(Greeting::open(&g, Some(&shop)), Some(trade));
    }
}
