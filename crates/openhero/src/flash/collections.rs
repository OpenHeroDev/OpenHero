//! The Collections window's host side: reading the install's collection
//! records once on a worker, handing them to the HUD, opening an item's
//! details and claiming an item into the bag.
//!
//! The window's calls and their layouts are in `flash_hud::collections` and
//! `docs/handlers-collections.md`.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use flash_hud::Value;
use flash_hud::collections::{Collections, Look};

use super::inventory_ui::PlayerInventory;

/// Where the worker is.
enum Load {
    Idle,
    Working,
    /// Read, not yet given to the HUD.
    Ready(Arc<Collections>),
    Done,
}

static LOAD: Mutex<Load> = Mutex::new(Load::Idle);
/// The collection as read, for the commands that name an item.
static LOADED: Mutex<Option<Arc<Collections>>> = Mutex::new(None);
/// Item ids the window asked to open and to claim, in order.
static OPEN: Mutex<Vec<u32>> = Mutex::new(Vec::new());
static CLAIM: Mutex<Vec<u32>> = Mutex::new(Vec::new());

/// A string table's entries by string id (the high 32 bits): the name
/// (variant 0) and the text (variant 1).
fn texts(install: &tor_vfs::Install, table: &str) -> HashMap<u64, (String, String)> {
    use fmt_swtor::stb;
    let mut out: HashMap<u64, (String, String)> = HashMap::new();
    let Some(Ok(bytes)) = install.read(&stb::path("en-us", table)) else {
        return out;
    };
    for e in stb::read(&bytes).unwrap_or_default() {
        let slot = out.entry(e.id >> 32).or_default();
        match e.id & 0xffff_ffff {
            0 => slot.0 = e.text.to_string(),
            1 => slot.1 = e.text.to_string(),
            _ => {}
        }
    }
    out
}

/// Read the collection: categories and items from the two prototypes, the
/// category names from `str.gui.collection`, each piece's look from its
/// `itm.*` record and `str.itm`. `None` when the install lacks the records.
pub(super) fn load(
    install: &tor_vfs::Install,
    catalog: &swtor_world::catalog::PrototypeCatalog,
) -> Option<Collections> {
    let started = std::time::Instant::now();
    let categories = catalog
        .fields_by_name(install, "colCollectionCategoriesPrototype")
        .ok()?;
    let items = catalog
        .fields_by_name(install, "colCollectionItemsPrototype")
        .ok()?;
    // A category's name is its string id, whole, in the window's own table.
    let names: HashMap<u64, String> = {
        let bytes = install
            .read(&fmt_swtor::stb::path("en-us", "gui.collection"))
            .and_then(Result::ok);
        bytes
            .as_deref()
            .and_then(|b| fmt_swtor::stb::read(b).ok())
            .map(|entries| {
                entries
                    .iter()
                    .map(|e| (e.id, e.text.to_string()))
                    .collect()
            })
            .unwrap_or_default()
    };
    let mut collection = Collections::parse(&categories, &items, &|id| names.get(&id).cloned());
    let wanted = collection.wanted_records();
    let itm_text = texts(install, "itm");
    use fmt_swtor::gom::known::ItemRecord;
    let looks = catalog.read_objects(install, &wanted, |_, fields| {
        let record = ItemRecord::from_fields(fields);
        let (name, description) = record
            .name_encoded
            .as_deref()
            .and_then(fmt_swtor::stb::parse_ref)
            .and_then(|(_, id)| itm_text.get(&(id >> 32)))
            .cloned()
            .unwrap_or_default();
        Look {
            name,
            icon: record.icon.unwrap_or_default(),
            quality: record.base_quality.unwrap_or(1).max(0) as u32,
            description,
        }
    });
    collection.looks = looks;
    eprintln!(
        "collections: {} categories, {} items, {} pieces read in {} ms",
        collection.categories.len(),
        collection.items.len(),
        collection.looks.len(),
        started.elapsed().as_millis()
    );
    Some(collection)
}

/// The commands the Collections window sends the host. `true` when `name`
/// was one of them.
pub(crate) fn take_command(name: &str, args: &[Value]) -> bool {
    let id = || match args.first() {
        Some(Value::Number(n)) if *n >= 1.0 => Some(*n as u32),
        Some(Value::String(s)) => s.trim().parse().ok(),
        _ => None,
    };
    let queue = match name {
        // The inspect button: open the details window for the item.
        "cmdGUIRequestOpenCollectionItemDetails" => &OPEN,
        // The claim button: a copy of the item into the bag.
        "cmdReclaimCollectionItems" => &CLAIM,
        // The store is not in the game.
        "cmdOpenCollectionsPurchaseReclaimDialog"
        | "cmdsMTXSRequestWindowAtItem" => return true,
        _ => return false,
    };
    if let (Some(id), Ok(mut q)) = (id(), queue.lock()) {
        q.push(id);
    }
    true
}

/// Once a frame: start the read the first time the install can answer, hand
/// the result to the HUD, and do the window's requests.
pub(super) fn drive(
    thread: &flash_hud::HudThread,
    inventory: &mut PlayerInventory,
    install: &Arc<tor_vfs::Install>,
    catalog: &Arc<swtor_world::catalog::PrototypeCatalog>,
) {
    let Ok(mut load_state) = LOAD.lock() else {
        return;
    };
    match &*load_state {
        Load::Idle => {
            *load_state = Load::Working;
            let (install, catalog) = (install.clone(), catalog.clone());
            let spawned = std::thread::Builder::new()
                .name("openhero-collections".into())
                .spawn(move || {
                    let read = load(&install, &catalog);
                    if let Ok(mut state) = LOAD.lock() {
                        *state = match read {
                            Some(c) => Load::Ready(Arc::new(c)),
                            None => {
                                eprintln!("collections: the install's records were not read");
                                Load::Done
                            }
                        };
                    }
                });
            if spawned.is_err() {
                *load_state = Load::Done;
            }
            return;
        }
        Load::Ready(_) => {
            if let Load::Ready(c) = std::mem::replace(&mut *load_state, Load::Done) {
                if let Ok(mut loaded) = LOADED.lock() {
                    *loaded = Some(c.clone());
                }
                thread.set_collections_arc(c);
            }
        }
        Load::Working | Load::Done => {}
    }
    drop(load_state);
    let Some(collection) = LOADED.lock().ok().and_then(|l| l.clone()) else {
        return;
    };
    let open: Vec<u32> = OPEN.lock().map(|mut q| std::mem::take(&mut *q)).unwrap_or_default();
    for id in open {
        if let Some(item) = collection.item(id) {
            thread.invoke("openCollectionItemDetails", collection.details(item));
        }
    }
    let claims: Vec<u32> = CLAIM.lock().map(|mut q| std::mem::take(&mut *q)).unwrap_or_default();
    if !claims.is_empty() {
        // Read once, so the HUD side can print it without the install.
        let full_text = super::inventory_ui::inventory_full_text(Some(install));
        for id in claims {
            let Some(item) = collection.item(id) else {
                continue;
            };
            if let Claim::BagFull { .. } = claim(&collection, item, inventory, install, catalog) {
                thread.invoke(
                    "addChatMessage",
                    vec![
                        Value::Number(0.0),
                        Value::Number(f64::from(0xFF6666u32)),
                        Value::String(full_text.clone()),
                    ],
                );
            }
        }
    }
}

/// What a claim did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Claim {
    /// Every piece went to the bag, in these 1-based slots.
    Claimed(Vec<u32>),
    /// Fewer free bag slots than pieces: nothing was given.
    BagFull { needed: usize, free: usize },
}

/// Whether `pieces` items fit in the bag: SWTOR gives a set whole or not
/// at all.
pub(super) fn claim_fits(inventory: &PlayerInventory, pieces: usize) -> Claim {
    let free = inventory.bag_free();
    if free < pieces {
        Claim::BagFull {
            needed: pieces,
            free,
        }
    } else {
        Claim::Claimed(Vec::new())
    }
}

/// The root category an item is listed under (Armor, Weapons, Mounts,
/// Pets, Emotes, ...), not counting the lists every item is in (All,
/// Recently Added, Items By Pack).
fn root_name(collection: &Collections, item: &flash_hud::collections::Item) -> String {
    let Some(at) = collection.items.iter().position(|i| i.id == item.id) else {
        return String::new();
    };
    for category in &collection.categories {
        if !category.items.contains(&at) {
            continue;
        }
        let mut root = category;
        while root.parent != 0 {
            match collection.category(root.parent) {
                Some(parent) => root = parent,
                None => break,
            }
        }
        if !root.fancy {
            return root.name.clone();
        }
    }
    String::new()
}

/// SWTOR's claim ("transfer a copy to your inventory"): a copy of every
/// piece of the item goes to the bag, read from its item record by id
/// ([`PlayerInventory::add_item_id_to_bag`]; most item names are not in the
/// catalog's index). Armour and weapons can then be worn; mounts, pets,
/// emotes and the like land in the bag too, with no use yet.
fn claim(
    collection: &Collections,
    item: &flash_hud::collections::Item,
    inventory: &mut PlayerInventory,
    install: &tor_vfs::Install,
    catalog: &swtor_world::catalog::PrototypeCatalog,
) -> Claim {
    let pieces = if item.pieces.is_empty() {
        &item.display
    } else {
        &item.pieces
    };
    let kind = root_name(collection, item);
    let name = collection.item_name(item);
    if let full @ Claim::BagFull { .. } = claim_fits(inventory, pieces.len()) {
        eprintln!("collections: claim of {name} ({kind}) refused: {full:?}");
        return full;
    }
    let mut slots = Vec::new();
    for record in pieces {
        match inventory.add_item_id_to_bag(install, catalog, *record) {
            Some(slot) => {
                let id = inventory.bag[slot as usize - 1].as_ref().map(|i| i.id);
                let wearable = inventory.bag[slot as usize - 1]
                    .as_ref()
                    .is_some_and(|i| i.equip_slot.is_some());
                eprintln!(
                    "collections: claimed {record:#x} ({}) into bag slot {slot}, item {id:?}{}",
                    id.and_then(|id| inventory.item_records.get(&id).cloned())
                        .unwrap_or_default(),
                    if wearable {
                        ", wearable"
                    } else {
                        "; no use yet (no system for it)"
                    }
                );
                slots.push(slot);
            }
            None => eprintln!("collections: item record {record:#x} could not be read"),
        }
    }
    eprintln!(
        "collections: claimed {name} ({kind}): {} of {} pieces",
        slots.len(),
        pieces.len()
    );
    Claim::Claimed(slots)
}

#[cfg(test)]
mod tests {
    use super::*;
    use flash_hud::panels::ItemEntry;

    #[test]
    fn a_claim_needs_room_for_every_piece() {
        let mut inv = PlayerInventory::default();
        assert_eq!(claim_fits(&inv, 3), Claim::Claimed(Vec::new()));
        for slot in inv.bag.iter_mut().skip(2) {
            *slot = Some(ItemEntry::default());
        }
        assert_eq!(
            claim_fits(&inv, 3),
            Claim::BagFull {
                needed: 3,
                free: 2
            }
        );
        assert_eq!(claim_fits(&inv, 2), Claim::Claimed(Vec::new()));
    }
}
