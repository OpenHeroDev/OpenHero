//! The vendor's stock, and the trade behind the vendor window
//! (`super::game_windows`): stock resolution, buying, selling,
//! sell-junk, and buyback state and AS2 synchronization.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use bevy::prelude::*;
use bevy::tasks::{Task, block_on, poll_once};
use flash_hud::panels::ItemEntry;
use flash_hud::{HudThread, Value};
use swtor_world::currencies::Price;
use swtor_world::item_catalog::ItemCatalog;
use viewer::tune::Tunable as _;

use super::currencies::{Purse, full_price_text};
use super::inventory_ui::{self, PlayerInventory};
use crate::loot_tables::QUALITY_CHEAP;

/// Non-colliding `GameData` UI ID base for vendor offers (`0x5000_0000`).
pub(crate) const VENDOR_OFFER_ID_BASE: u32 = 0x5000_0000;
/// Non-colliding `GameData` UI ID base for vendor buyback slots (`0x5800_0000`).
pub(crate) const VENDOR_BUYBACK_ID_BASE: u32 = 0x5800_0000;
/// Maximum number of items kept in the vendor buyback tab.
pub(crate) const MAX_BUYBACK: usize = 12;
/// Maximum number of offers resolved for a single vendor.
const MAX_OFFERS: usize = 24;
/// Maximum FQN candidates decoded per vendor stock resolution.
const MAX_DECODE_CANDIDATES: usize = 64;

const ARMOR_SLOTS: &[&str] = &["chest", "feet", "hands", "head", "legs", "waist", "wrists"];
const WEAPON_KINDS: &[&str] = &[
    "blaster",
    "cannon",
    "rifle",
    "rifle_sniper",
    "shotgun",
    "vibroblade",
    "vibroknife",
    "electrostaff",
    "focus",
    "generator",
    "shield",
    "mdps1",
    "cdps1",
    "lightsaber",
    "polesaber",
];

#[derive(Debug, Clone)]
pub(crate) struct VendorOffer {
    pub unique_id: u32,
    pub ui_id: u32,
    pub fqn: String,
    pub item: ItemEntry,
    /// The credits it costs.
    pub buy_price: u32,
    /// What it costs in other currencies, on top of the credits.
    pub currency_prices: Vec<Price>,
    pub sell_value: u32,
    pub armor_type: String,
}

#[derive(Debug, Clone)]
pub(crate) struct BuybackEntry {
    pub item: ItemEntry,
    pub record: Option<String>,
    pub price: u32,
    pub sell_value: u32,
    pub armor_type: String,
}

/// Active vendor window state and per-package stock cache.
#[derive(Resource, Default)]
pub(crate) struct VendorSession {
    pub open: bool,
    pub vendor_record: String,
    pub vendor_name: String,
    pub vendor_pos: [i32; 3],
    pub can_repair: bool,
    pub offers: Vec<VendorOffer>,
    pub buyback: Vec<BuybackEntry>,
    /// Bag `item.id -> purchase_price` for full-price non-buyback refunds during
    /// the current open session.
    pub bought_this_session: HashMap<u32, u32>,
    /// The other currencies paid for those items, by the same ids.
    currencies_paid: HashMap<u32, Vec<Price>>,
    stock_cache: HashMap<StockKey, Vec<VendorOffer>>,
    item_catalog: Option<Arc<ItemCatalog>>,
    /// The vendor the player asked for last, until the window opens.
    asked: Option<Asked>,
}

/// What a vendor's stock depends on, which is its packages and the level of the
/// player.
type StockKey = (Vec<String>, u8);

fn stock_key(npc: &viewer::Npc, player_level: u8) -> StockKey {
    let mut packages = npc.vendor_packages.clone();
    packages.sort();
    let is_starter = packages
        .iter()
        .any(|p| p.to_ascii_lowercase().contains("tier01"));
    let level = if is_starter { 0 } else { player_level.max(1) };
    (packages, level)
}

struct Asked {
    npc: viewer::Npc,
    player_level: u8,
    /// The worker that reads the stock, and the list of all items for it. There
    /// is none when the stock is known.
    stock: Option<Task<(Vec<VendorOffer>, Option<Arc<ItemCatalog>>)>>,
}

/// Extracts `.level_NNN` from an item FQN without touching GOM fields.
fn fqn_level(fqn: &str) -> Option<u32> {
    let idx = fqn.find(".level_")?;
    let rest = &fqn[idx + ".level_".len()..];
    let digits = rest
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(rest.len());
    if digits == 0 {
        return None;
    }
    rest[..digits].parse::<u32>().ok()
}

/// Computes `(buy_price, sell_value)` from decoded item metadata.
pub(crate) fn compute_prices(
    raw_value: u32,
    item_rating: u32,
    quality: u32,
    sell_value: u32,
) -> (u32, u32) {
    let buy_price = if raw_value > 0 {
        raw_value.max(10).saturating_mul(4)
    } else {
        (item_rating
            .saturating_mul(quality.max(1))
            .saturating_mul(15))
        .max(25)
    };
    (buy_price.max(sell_value), sell_value)
}

#[derive(Default)]
struct PackageIntent {
    is_starter: bool,
    want_light: bool,
    want_medium: bool,
    want_heavy: bool,
    want_any_armor: bool,
    want_weapons: bool,
    want_med: bool,
    want_stim: bool,
    want_mod: bool,
    want_gift: bool,
    want_general: bool,
}

impl PackageIntent {
    fn from_packages(packages: &[String]) -> Self {
        let mut out = Self::default();
        for raw in packages {
            let p = raw.to_ascii_lowercase();
            if p.contains("tier01") {
                out.is_starter = true;
            }
            if p.contains("armor.light") || p.ends_with(".light") {
                out.want_light = true;
            } else if p.contains("armor.medium") || p.ends_with(".medium") {
                out.want_medium = true;
            } else if p.contains("armor.heavy") || p.ends_with(".heavy") {
                out.want_heavy = true;
            } else if p.contains("armor") {
                out.want_any_armor = true;
            }
            if p.contains("weapon")
                || p.contains("saber")
                || p.contains("blaster")
                || p.contains("armstech")
            {
                out.want_weapons = true;
            }
            if p.contains("med_center") || p.contains("medical") || p.contains("medpac") {
                out.want_med = true;
            }
            if p.contains("stim") || p.contains("adrenal") {
                out.want_stim = true;
            }
            if p.contains("mod") || p.contains("enhancement") || p.contains("cybertech") {
                out.want_mod = true;
            }
            if p.contains("gift") || p.contains("companion") {
                out.want_gift = true;
            }
            if p.contains("general") || p.contains("cantina") || p.contains("specialty") {
                out.want_general = true;
            }
        }
        if !out.want_light
            && !out.want_medium
            && !out.want_heavy
            && !out.want_any_armor
            && !out.want_weapons
            && !out.want_med
            && !out.want_stim
            && !out.want_mod
            && !out.want_gift
        {
            out.want_general = true;
        }
        out
    }

    fn want_armor(&self) -> bool {
        self.want_light || self.want_medium || self.want_heavy || self.want_any_armor
    }

    fn matches_random_fqn(&self, fqn: &str) -> bool {
        let Some(rest) = fqn.strip_prefix("itm.eq.random.") else {
            return false;
        };
        if rest.ends_with("_bol") || rest.contains(".artifact.") {
            return false;
        }
        let mut parts = rest.split('.');
        let Some(first) = parts.next() else {
            return false;
        };
        if ARMOR_SLOTS.contains(&first) {
            if !self.want_armor() && !self.want_general {
                return false;
            }
            let Some(weight) = parts.next() else {
                return false;
            };
            if self.want_any_armor || self.want_general {
                return matches!(weight, "light" | "medium" | "heavy");
            }
            return (self.want_light && weight == "light")
                || (self.want_medium && weight == "medium")
                || (self.want_heavy && weight == "heavy");
        }
        if WEAPON_KINDS.contains(&first) {
            return self.want_weapons || self.want_general;
        }
        false
    }
}

/// Pre-filters vendor stock directly from the shared [`swtor_world::item_catalog::ItemCatalog`]
/// by NPC specialty (`medpac`, `armor`, `weapon`, `mod`, `gift`, `stim`, `general`)
/// and area level band without per-open `PrototypeCatalog` scans.
pub(crate) fn prefilter_vendor_from_item_catalog(
    item_catalog: &swtor_world::item_catalog::ItemCatalog,
    packages: &[String],
    player_level: u8,
) -> Vec<String> {
    use swtor_world::item_catalog::{ItemCategory, level_band};

    let intent = PackageIntent::from_packages(packages);
    let target_band = if intent.is_starter {
        0
    } else {
        level_band(u16::from(player_level.max(1)))
    };
    let bands = [target_band, target_band.saturating_sub(1)];

    let mut categories = Vec::new();
    if intent.want_med || intent.want_stim || intent.want_general {
        categories.push(ItemCategory::MedpacStim);
    }
    if intent.want_armor() || intent.want_general {
        categories.push(ItemCategory::Armor);
    }
    if intent.want_weapons || intent.want_general {
        categories.push(ItemCategory::Weapon);
    }
    if intent.want_mod || intent.want_general {
        categories.push(ItemCategory::ModEnhancement);
    }
    if intent.want_gift {
        categories.push(ItemCategory::CompanionGift);
    }
    if categories.is_empty() {
        categories.push(ItemCategory::MedpacStim);
        categories.push(ItemCategory::Armor);
        categories.push(ItemCategory::Weapon);
    }

    let mut out = Vec::new();
    for band in bands {
        for &cat in &categories {
            for quality in [3u8, 2u8, 4u8] {
                for entry in item_catalog.bucket_items(band, quality, cat) {
                    if intent.want_med && !intent.want_stim && entry.fqn.contains(".stim") {
                        continue;
                    }
                    if intent.want_stim && !intent.want_med && entry.fqn.contains(".medpac") {
                        continue;
                    }
                    if cat == ItemCategory::Armor && !intent.want_any_armor && !intent.want_general
                    {
                        let matches_weight = match entry.armor_spec {
                            Some(5_763_611_092_890_301_551) => intent.want_light,
                            Some(589_686_270_506_543_030) => intent.want_medium,
                            Some(1_138_086_775_958_122_321 | -8_622_546_409_652_942_944) => {
                                intent.want_heavy
                            }
                            _ => true,
                        };
                        if !matches_weight {
                            continue;
                        }
                    }
                    out.push(entry.fqn.clone());
                    if out.len() >= MAX_DECODE_CANDIDATES {
                        return out;
                    }
                }
            }
        }
    }
    out
}

/// Pre-filters `PrototypeCatalog` item FQNs by package category and level before
/// decoding GOM fields so opening a vendor never scans all 200k+ items.
pub(crate) fn prefilter_vendor_fqns(
    catalog: &swtor_world::catalog::PrototypeCatalog,
    packages: &[String],
    player_level: u8,
) -> Vec<String> {
    let intent = PackageIntent::from_packages(packages);
    let min_level = if intent.is_starter {
        1
    } else {
        u32::from(player_level.max(1)).saturating_sub(4).max(1)
    };
    let max_level = if intent.is_starter {
        10
    } else {
        u32::from(player_level.max(1)) + 2
    };

    let level_ok = |fqn: &str| match fqn_level(fqn) {
        Some(lvl) => (min_level..=max_level).contains(&lvl),
        None => intent.is_starter,
    };

    let mut armor_or_general = Vec::new();
    let mut weapons = Vec::new();
    let mut consumables = Vec::new();

    if intent.want_med || intent.want_general {
        for prefix in ["itm.potion.", "itm.gen."] {
            for fqn in catalog.names_starting_with(prefix) {
                let lower = fqn.to_ascii_lowercase();
                if lower.ends_with("_bol") || lower.contains(".quest.") {
                    continue;
                }
                if intent.want_med
                    && !(lower.contains("medpac")
                        || lower.contains("stim")
                        || lower.contains("adrenal")
                        || lower.contains("potion"))
                {
                    continue;
                }
                if level_ok(&fqn) {
                    consumables.push(fqn);
                }
            }
        }
    }

    if intent.want_armor() || intent.want_weapons || intent.want_general || consumables.is_empty() {
        for fqn in catalog.names_starting_with("itm.eq.random.") {
            if !level_ok(&fqn) {
                continue;
            }
            if intent.matches_random_fqn(&fqn) {
                let is_weapon = fqn
                    .strip_prefix("itm.eq.random.")
                    .and_then(|r| r.split('.').next())
                    .is_some_and(|k| WEAPON_KINDS.contains(&k));
                if is_weapon {
                    weapons.push(fqn);
                } else {
                    armor_or_general.push(fqn);
                }
            }
        }
    }

    if intent.want_weapons || intent.want_general || (intent.want_med && consumables.is_empty()) {
        for fqn in catalog.names_starting_with("itm.gen.quest.starting_items.") {
            if !fqn.ends_with("_bol") {
                weapons.push(fqn);
            }
        }
    }
    if intent.want_armor() || intent.want_general || (intent.want_med && consumables.is_empty()) {
        for fqn in catalog.names_starting_with("itm.custom.vanity.origin_story.") {
            if !fqn.ends_with("_bol") {
                armor_or_general.push(fqn);
            }
        }
    }

    // Spread candidates across slots and categories before capping decode count
    // so armor vendors get all slots and general vendors get both weapons and gear.
    armor_or_general.sort();
    armor_or_general.dedup();
    weapons.sort();
    weapons.dedup();
    consumables.sort();
    consumables.dedup();

    // Order random armor by (level, rarity, fqn) and diversify across slots.
    let diversify_armor = |list: Vec<String>| -> Vec<String> {
        let mut by_slot: HashMap<String, Vec<String>> = HashMap::new();
        for fqn in list {
            let key = fqn
                .strip_prefix("itm.eq.random.")
                .and_then(|r| r.split('.').next())
                .unwrap_or("other")
                .to_string();
            by_slot.entry(key).or_default().push(fqn);
        }
        let mut slots: Vec<String> = by_slot.keys().cloned().collect();
        slots.sort();
        let mut out = Vec::new();
        let mut idx = 0usize;
        loop {
            let mut progressed = false;
            for slot in &slots {
                if let Some(item) = by_slot.get(slot).and_then(|v| v.get(idx)) {
                    out.push(item.clone());
                    progressed = true;
                }
            }
            if !progressed || out.len() >= MAX_DECODE_CANDIDATES {
                break;
            }
            idx += 1;
        }
        out
    };

    let diversified_armor = diversify_armor(armor_or_general);

    let mut combined = Vec::new();
    let max_len = diversified_armor
        .len()
        .max(weapons.len())
        .max(consumables.len());
    for i in 0..max_len {
        if let Some(c) = consumables.get(i) {
            combined.push(c.clone());
        }
        if let Some(w) = weapons.get(i) {
            combined.push(w.clone());
        }
        if let Some(a) = diversified_armor.get(i) {
            combined.push(a.clone());
        }
        if combined.len() >= MAX_DECODE_CANDIDATES {
            break;
        }
    }

    // Fallback when a specialized package (e.g. med_center) had no indexed
    // potion/consumable names in the catalog.
    if combined.is_empty() {
        for fqn in catalog.names_starting_with("itm.eq.random.") {
            if level_ok(&fqn) && !fqn.ends_with("_bol") {
                combined.push(fqn);
                if combined.len() >= MAX_DECODE_CANDIDATES {
                    break;
                }
            }
        }
    }

    combined.truncate(MAX_DECODE_CANDIDATES);
    combined
}

/// Resolves deterministic vendor stock from `.tor` records for `packages`.
#[allow(dead_code)]
pub(crate) fn resolve_stock_for_packages(
    install: &tor_vfs::Install,
    catalog: &swtor_world::catalog::PrototypeCatalog,
    packages: &[String],
    player_level: u8,
) -> Vec<VendorOffer> {
    resolve_stock_for_packages_with_item_catalog(install, catalog, None, packages, player_level)
}

/// Resolves deterministic vendor stock using `ItemCatalog` when available,
/// falling back to `PrototypeCatalog` FQN prefiltering.
pub(crate) fn resolve_stock_for_packages_with_item_catalog(
    install: &tor_vfs::Install,
    catalog: &swtor_world::catalog::PrototypeCatalog,
    item_catalog: Option<&swtor_world::item_catalog::ItemCatalog>,
    packages: &[String],
    player_level: u8,
) -> Vec<VendorOffer> {
    let intent = PackageIntent::from_packages(packages);
    let min_level = if intent.is_starter {
        1
    } else {
        u32::from(player_level.max(1)).saturating_sub(4).max(1)
    };
    let max_level = if intent.is_starter {
        10
    } else {
        u32::from(player_level.max(1)) + 2
    };

    let mut candidates = item_catalog
        .map(|ic| prefilter_vendor_from_item_catalog(ic, packages, player_level))
        .unwrap_or_default();
    if candidates.is_empty() {
        candidates = prefilter_vendor_fqns(catalog, packages, player_level);
    }
    if candidates.is_empty() {
        return Vec::new();
    }
    let resolved = inventory_ui::items_with_meta_from_records(install, catalog, &candidates);
    let mut offers = Vec::new();
    for (fqn, maybe) in candidates.into_iter().zip(resolved) {
        let Some(res) = maybe else {
            continue;
        };
        if res.entry.name.is_empty() || res.entry.icon.is_empty() {
            continue;
        }
        if res.base_level < min_level || res.base_level > max_level {
            continue;
        }
        let unique_id = (offers.len() + 1) as u32;
        let ui_id = VENDOR_OFFER_ID_BASE | unique_id;
        let (buy_price, sell_value) = compute_prices(
            res.raw_value,
            res.entry.item_rating,
            res.entry.quality,
            res.sell_value,
        );
        let mut item = res.entry;
        item.id = ui_id;
        offers.push(VendorOffer {
            unique_id,
            ui_id,
            fqn,
            item,
            buy_price,
            // The install holds no price in a currency. The live game's
            // servers send them.
            currency_prices: Vec::new(),
            sell_value,
            armor_type: res.armor_type,
        });
        if offers.len() >= MAX_OFFERS {
            break;
        }
    }
    offers
}

/// Whether the bag holds an item Sell Junk would sell.
pub(super) fn has_junk(inventory: &PlayerInventory) -> bool {
    inventory
        .bag
        .iter()
        .take(inventory.bag_capacity.min(inventory_ui::BAG_STORAGE))
        .flatten()
        .any(|it| it.quality <= QUALITY_CHEAP)
}

/// Writes a line in the player's chat.
pub(super) fn emit_chat(thread: Option<&HudThread>, color: u32, text: String) {
    if let Some(t) = thread {
        t.invoke(
            "addChatMessage",
            vec![
                Value::Number(0.0),
                Value::Number(f64::from(color)),
                Value::String(text),
            ],
        );
    }
}

fn emit_money(thread: Option<&HudThread>, credits: i64) {
    if let Some(t) = thread {
        t.invoke(
            "setPlayerMoney",
            vec![
                Value::String(crate::taxi::credits_text(credits)),
                Value::Number(credits as f64),
            ],
        );
    }
}

impl VendorSession {
    pub(crate) fn is_buyback_ui_id(&self, id: u32) -> bool {
        (0..self.buyback.len()).any(|idx| (VENDOR_BUYBACK_ID_BASE | idx as u32) == id)
    }

    pub(crate) fn find_offer(&self, id: u32) -> Option<&VendorOffer> {
        self.offers
            .iter()
            .find(|o| o.ui_id == id || o.unique_id == id)
    }

    pub(crate) fn find_buyback(&self, ui_id: u32) -> Option<ItemEntry> {
        let idx =
            (0..self.buyback.len()).find(|&i| (VENDOR_BUYBACK_ID_BASE | i as u32) == ui_id)?;
        let mut item = self.buyback[idx].item.clone();
        item.id = ui_id;
        Some(item)
    }

    /// A name for the entry at this place of the buyback list. It comes from
    /// the item's own id, so it stays when entries before it come and go,
    /// which the id for the HUD does not. An id that is there twice gets a
    /// number too, counted from the oldest entry.
    pub(crate) fn buyback_key(&self, place: usize) -> Option<String> {
        let id = self.buyback.get(place)?.item.id;
        let older = &self.buyback[place + 1..];
        Some(match older.iter().filter(|x| x.item.id == id).count() {
            0 => id.to_string(),
            n => format!("{id}.{n}"),
        })
    }

    /// The place of the entry with this [`Self::buyback_key`].
    pub(crate) fn buyback_place(&self, key: &str) -> Option<usize> {
        (0..self.buyback.len()).find(|n| self.buyback_key(*n).as_deref() == Some(key))
    }

    /// Tells the HUD of the items to buy back, which it draws while one is
    /// dragged.
    fn sync_buyback_hud(&self, thread: Option<&HudThread>) {
        let Some(thread) = thread else {
            return;
        };
        let mut new_ids = HashSet::new();
        for (idx, entry) in self.buyback.iter().enumerate() {
            let ui_id = VENDOR_BUYBACK_ID_BASE | (idx as u32);
            let mut ui_item = entry.item.clone();
            ui_item.id = ui_id;
            thread.set_item(ui_item);
            thread.set_item_sell_value(ui_id, entry.price);
            thread.set_item_armor_type(ui_id, entry.armor_type.clone());
            new_ids.insert(ui_id);
        }
        thread.set_buyback_items(new_ids);
    }

    /// The player asks for the window of `npc`. A worker reads the stock, and
    /// [`Self::ready`] answers once it is there.
    fn ask(
        &mut self,
        npc: viewer::Npc,
        player_level: u8,
        install: Arc<tor_vfs::Install>,
        catalog: Arc<swtor_world::catalog::PrototypeCatalog>,
    ) {
        let key = stock_key(&npc, player_level);
        // Another click on the same vendor does not start the worker again.
        if let Some(asked) = &mut self.asked
            && stock_key(&asked.npc, asked.player_level) == key
        {
            asked.npc = npc;
            return;
        }
        let known = self.stock_cache.contains_key(&key);
        let stock = (!known).then(|| {
            let packages = npc.vendor_packages.clone();
            let items = self.item_catalog.clone();
            viewer::loaders::pool().spawn(async move {
                let items = items.or_else(|| ItemCatalog::shared(&install).ok());
                let offers = resolve_stock_for_packages_with_item_catalog(
                    &install,
                    &catalog,
                    items.as_deref(),
                    &packages,
                    player_level,
                );
                (offers, items)
            })
        });
        self.asked = Some(Asked {
            npc,
            player_level,
            stock,
        });
    }

    /// The vendor the player asked for and the player's level then, once the
    /// stock is known.
    fn ready(&mut self) -> Option<(viewer::Npc, u8)> {
        if let Some(stock) = &mut self.asked.as_mut()?.stock {
            let (offers, items) = block_on(poll_once(stock))?;
            let asked = self.asked.as_ref()?;
            let key = stock_key(&asked.npc, asked.player_level);
            self.stock_cache.insert(key, offers);
            self.item_catalog = items;
        }
        let asked = self.asked.take()?;
        Some((asked.npc, asked.player_level))
    }

    /// Opens the trade with `npc`, resolving and caching stock if needed.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn open_npc(
        &mut self,
        npc: &viewer::Npc,
        player_level: u8,
        install: &tor_vfs::Install,
        catalog: &swtor_world::catalog::PrototypeCatalog,
        credits: i64,
        thread: &HudThread,
    ) {
        let offers = self
            .stock_cache
            .entry(stock_key(npc, player_level))
            .or_insert_with(|| {
                resolve_stock_for_packages_with_item_catalog(
                    install,
                    catalog,
                    ItemCatalog::shared(install).ok().as_deref(),
                    &npc.vendor_packages,
                    player_level,
                )
            })
            .clone();

        let same_vendor = self.open && self.vendor_record == npc.record;
        if !same_vendor {
            self.buyback.clear();
            self.bought_this_session.clear();
            self.currencies_paid.clear();
            self.sync_buyback_hud(Some(thread));
        }

        self.open = true;
        self.vendor_record = npc.record.clone();
        self.vendor_name = npc
            .screen_name
            .clone()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| npc.name.clone());
        self.vendor_pos = npc.stands_at();
        self.can_repair = npc.vendor_repair;
        self.offers = offers;

        for offer in &self.offers {
            thread.set_item(offer.item.clone());
            thread.set_item_sell_value(offer.ui_id, offer.sell_value);
            thread.set_item_armor_type(offer.ui_id, offer.armor_type.clone());
        }

        emit_money(Some(thread), credits);
        thread.set_vendor_open(true);
    }

    /// Ends the trade and clears session-scoped buyback/refund state.
    pub(crate) fn close(&mut self, thread: &HudThread) {
        if !self.open {
            return;
        }
        self.open = false;
        self.buyback.clear();
        self.bought_this_session.clear();
        self.currencies_paid.clear();
        self.sync_buyback_hud(Some(thread));
        thread.set_vendor_open(false);
    }

    /// Buys a vendor offer into a free (or requested empty) bag slot. The
    /// whole price is paid and the item is placed, or nothing changes.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn buy_offer(
        &mut self,
        item_spec: u32,
        unique_id: u32,
        target_slot: i32,
        inventory: &mut PlayerInventory,
        taxis: &mut crate::taxi::Taxis,
        purse: &mut Purse,
        thread: Option<&HudThread>,
        install: Option<&tor_vfs::Install>,
    ) -> bool {
        if !self.open {
            return false;
        }
        let Some(offer) = self
            .offers
            .iter()
            .find(|o| o.ui_id == item_spec || o.unique_id == unique_id)
            .cloned()
        else {
            return false;
        };
        if taxis.credits() < i64::from(offer.buy_price) {
            emit_chat(thread, 0xFF6666, "Insufficient Credits".into());
            return false;
        }
        if let Err(why) = purse.can_pay(&offer.currency_prices) {
            emit_chat(thread, 0xFF6666, why);
            return false;
        }
        let mut item = offer.item.clone();
        item.id = 0;
        item.stack_count = 1;
        let placed_slot = if target_slot >= 1 {
            inventory.put_in_bag_at(target_slot, item, Some(&offer.fqn))
        } else {
            inventory.put_in_bag(item, Some(&offer.fqn))
        };
        let Some(slot_num) = placed_slot else {
            emit_chat(thread, 0xFF6666, inventory_ui::inventory_full_text(install));
            return false;
        };
        let assigned_id = inventory.bag[(slot_num as usize) - 1]
            .as_ref()
            .map(|it| it.id)
            .unwrap_or(0);
        if assigned_id != 0 {
            inventory.set_item_meta(assigned_id, offer.sell_value, offer.armor_type.clone());
            self.bought_this_session
                .insert(assigned_id, offer.buy_price);
            if !offer.currency_prices.is_empty() {
                self.currencies_paid
                    .insert(assigned_id, offer.currency_prices.clone());
            }
        }
        // Checked above, and nothing was spent since.
        let paid = purse.pay(&offer.currency_prices);
        debug_assert!(paid, "the price was checked");
        let next_credits = taxis.credits() - i64::from(offer.buy_price);
        taxis.set_credits(next_credits);
        emit_money(thread, next_credits);
        emit_chat(
            thread,
            0x66CCFF,
            format!(
                "Purchased {} for {}.",
                offer.item.name,
                full_price_text(offer.buy_price, &offer.currency_prices)
            ),
        );
        crate::ui_sound::request("play_gui_interface_vendor_purchaseitem");
        true
    }

    /// Sells a bag item strictly matching `item_id`. Items bought during the
    /// same open session refund their full purchase price without entering buyback.
    pub(crate) fn sell_bag_item(
        &mut self,
        item_id: u32,
        inventory: &mut PlayerInventory,
        taxis: &mut crate::taxi::Taxis,
        purse: &mut Purse,
        thread: Option<&HudThread>,
    ) -> bool {
        if !self.open {
            return false;
        }
        let Some(idx) = inventory
            .bag
            .iter()
            .take(inventory.bag_capacity.min(inventory_ui::BAG_STORAGE))
            .position(|slot| slot.as_ref().is_some_and(|it| it.id == item_id))
        else {
            return false;
        };
        let Some(item) = inventory.bag[idx].take() else {
            return false;
        };
        let unit_sell = inventory.sell_value_of(&item);
        let record = inventory.item_records.remove(&item_id);
        inventory.item_sell_values.remove(&item_id);
        let armor_type = inventory
            .item_armor_types
            .remove(&item_id)
            .unwrap_or_default();

        let returned = self.currencies_paid.remove(&item_id).unwrap_or_default();
        purse.refund(&returned);
        let gained = if let Some(refund) = self.bought_this_session.remove(&item_id) {
            i64::from(refund)
        } else {
            let total = unit_sell.saturating_mul(item.stack_count.max(1));
            self.buyback.insert(
                0,
                BuybackEntry {
                    item: item.clone(),
                    record,
                    price: total,
                    sell_value: unit_sell,
                    armor_type,
                },
            );
            self.buyback.truncate(MAX_BUYBACK);
            i64::from(total)
        };

        inventory.dirty = true;
        let next_credits = taxis.credits().saturating_add(gained);
        taxis.set_credits(next_credits);
        self.sync_buyback_hud(thread);
        emit_money(thread, next_credits);
        emit_chat(
            thread,
            0x66CCFF,
            format!(
                "Sold {} for {}.",
                item.name,
                full_price_text(u32::try_from(gained).unwrap_or(u32::MAX), &returned)
            ),
        );
        crate::ui_sound::request("play_gui_interface_vendor_sellitem");
        true
    }

    /// Sells all grey junk (`quality <= 1`) items in the bag at once.
    pub(crate) fn sell_junk(
        &mut self,
        inventory: &mut PlayerInventory,
        taxis: &mut crate::taxi::Taxis,
        purse: &mut Purse,
        thread: Option<&HudThread>,
    ) -> u32 {
        if !self.open {
            return 0;
        }
        let limit = inventory.bag_capacity.min(inventory_ui::BAG_STORAGE);
        let mut sold_count = 0u32;
        let mut total_credits = 0i64;
        for idx in 0..limit {
            let is_junk = inventory.bag[idx]
                .as_ref()
                .is_some_and(|it| it.quality <= QUALITY_CHEAP);
            if !is_junk {
                continue;
            }
            let Some(item) = inventory.bag[idx].take() else {
                continue;
            };
            let unit_sell = inventory.sell_value_of(&item);
            let record = inventory.item_records.remove(&item.id);
            inventory.item_sell_values.remove(&item.id);
            let armor_type = inventory
                .item_armor_types
                .remove(&item.id)
                .unwrap_or_default();
            purse.refund(&self.currencies_paid.remove(&item.id).unwrap_or_default());
            let gained = if let Some(refund) = self.bought_this_session.remove(&item.id) {
                refund
            } else {
                let price = unit_sell.saturating_mul(item.stack_count.max(1));
                self.buyback.insert(
                    0,
                    BuybackEntry {
                        item,
                        record,
                        price,
                        sell_value: unit_sell,
                        armor_type,
                    },
                );
                self.buyback.truncate(MAX_BUYBACK);
                price
            };
            total_credits = total_credits.saturating_add(i64::from(gained));
            sold_count += 1;
        }
        if sold_count == 0 {
            return 0;
        }
        inventory.dirty = true;
        let next_credits = taxis.credits().saturating_add(total_credits);
        taxis.set_credits(next_credits);
        self.sync_buyback_hud(thread);
        emit_money(thread, next_credits);
        emit_chat(
            thread,
            0x66CCFF,
            format!("Sold {sold_count} junk item(s) for {total_credits} credits."),
        );
        crate::ui_sound::request("play_gui_interface_vendor_sellitem");
        sold_count
    }

    /// Buys back an item from the buyback tab by its `VENDOR_BUYBACK_ID_BASE | slot` UI ID.
    pub(crate) fn buyback_item(
        &mut self,
        buyback_ui_id: u32,
        target_slot: i32,
        inventory: &mut PlayerInventory,
        taxis: &mut crate::taxi::Taxis,
        thread: Option<&HudThread>,
        install: Option<&tor_vfs::Install>,
    ) -> bool {
        if !self.open {
            return false;
        }
        let Some(slot_idx) =
            (0..self.buyback.len()).find(|&i| (VENDOR_BUYBACK_ID_BASE | i as u32) == buyback_ui_id)
        else {
            return false;
        };
        let price = self.buyback[slot_idx].price;
        if taxis.credits() < i64::from(price) {
            emit_chat(thread, 0xFF6666, "Insufficient Credits".into());
            return false;
        }
        let entry = &self.buyback[slot_idx];
        let placed_slot = if target_slot >= 1 {
            inventory.put_in_bag_at(target_slot, entry.item.clone(), entry.record.as_deref())
        } else {
            inventory.put_in_bag(entry.item.clone(), entry.record.as_deref())
        };
        let Some(bag_slot) = placed_slot else {
            emit_chat(thread, 0xFF6666, inventory_ui::inventory_full_text(install));
            return false;
        };
        let entry = self.buyback.remove(slot_idx);
        let assigned_id = inventory.bag[(bag_slot as usize) - 1]
            .as_ref()
            .map(|it| it.id)
            .unwrap_or(0);
        if assigned_id != 0 {
            inventory.set_item_meta(assigned_id, entry.sell_value, entry.armor_type);
        }
        let next_credits = taxis.credits() - i64::from(price);
        taxis.set_credits(next_credits);
        self.sync_buyback_hud(thread);
        emit_money(thread, next_credits);
        emit_chat(
            thread,
            0x66CCFF,
            format!("Bought back {} for {price} credits.", entry.item.name),
        );
        crate::ui_sound::request("play_gui_interface_vendor_purchaseitem");
        true
    }

    /// Repairs one equipped item matching `item_spec`, deducting credits and
    /// restoring its durability.
    pub(crate) fn repair_item(
        &mut self,
        item_spec: u32,
        inventory: &mut PlayerInventory,
        taxis: &mut crate::taxi::Taxis,
        thread: Option<&HudThread>,
    ) -> bool {
        if !self.open || !self.can_repair {
            return false;
        }
        let Some(item) = inventory
            .equipped
            .iter()
            .flatten()
            .find(|it| it.id == item_spec)
            .cloned()
        else {
            return false;
        };
        let cost = inventory.repair_cost_for(&item);
        if cost == 0 {
            return false;
        }
        if taxis.credits() < i64::from(cost) {
            emit_chat(thread, 0xFF6666, "Insufficient Credits".into());
            return false;
        }
        let next_credits = taxis.credits() - i64::from(cost);
        taxis.set_credits(next_credits);
        inventory.restore_durability(item_spec);
        inventory.dirty = true;
        emit_money(thread, next_credits);
        emit_chat(
            thread,
            0x66CCFF,
            format!("Repaired {} for {} credits.", item.name, cost),
        );
        true
    }

    /// Repairs all damaged equipped items at once, deducting credits and
    /// restoring full durability.
    pub(crate) fn repair_all(
        &mut self,
        inventory: &mut PlayerInventory,
        taxis: &mut crate::taxi::Taxis,
        thread: Option<&HudThread>,
    ) -> bool {
        if !self.open || !self.can_repair {
            return false;
        }
        let damaged = inventory.damaged_equipped_items();
        let total: u32 = damaged
            .iter()
            .map(|(_, c, _, _)| *c)
            .fold(0u32, u32::saturating_add);
        if total == 0 {
            return false;
        }
        if taxis.credits() < i64::from(total) {
            emit_chat(thread, 0xFF6666, "Insufficient Credits".into());
            return false;
        }
        let next_credits = taxis.credits() - i64::from(total);
        taxis.set_credits(next_credits);
        inventory.restore_all_durability();
        inventory.dirty = true;
        emit_money(thread, next_credits);
        emit_chat(
            thread,
            0x66CCFF,
            format!("Repaired all equipment for {total} credits."),
        );
        true
    }
}

/// Opens a requested vendor NPC and closes an open vendor if the player walks out of range.
#[allow(clippy::too_many_arguments)]
pub(super) fn sync(
    overlay: Option<ResMut<super::Overlay>>,
    mut vendor: ResMut<VendorSession>,
    game: Res<crate::Game>,
    mut inventory: ResMut<PlayerInventory>,
    mut taxis: Option<ResMut<crate::taxi::Taxis>>,
    install: Option<Res<viewer::SharedInstall>>,
    catalog: Option<Res<viewer::SharedCatalog>>,
) {
    let player_alive = game.world.unit(viewer::PLAYER).is_some_and(|u| u.alive());
    if inventory.last_player_alive && !player_alive {
        inventory.damage_equipped_on_defeat(inventory_ui::DEFEAT_DURABILITY_LOSS);
    }
    inventory.last_player_alive = player_alive;

    let Some(overlay) = overlay else { return };
    if let Some(npc) = crate::combat_input::take_vendor_open()
        && let (Some(inst), Some(cat)) = (install.as_deref(), catalog.as_deref())
    {
        vendor.ask(npc, game.player_level, inst.0.clone(), cat.0.clone());
    }
    if let Some((npc, player_level)) = vendor.ready()
        && let (Some(inst), Some(cat)) = (install.as_deref(), catalog.as_deref())
    {
        let credits = taxis
            .as_deref()
            .map_or(crate::taxi::START_CREDITS, |t| t.credits());
        vendor.open_npc(
            &npc,
            player_level,
            &inst.0,
            &cat.0,
            credits,
            &overlay.thread,
        );
    }

    if !vendor.open {
        return;
    }

    let close_for_distance = match game.world.unit(viewer::PLAYER) {
        Some(me) => {
            let max_reach = viewer::tune::Talk::current().interact_reach + 1.5;
            let dist = viewer::to_bevy(me.position).distance(viewer::to_bevy(vendor.vendor_pos));
            dist > max_reach
        }
        None => true,
    };
    if close_for_distance || game.talk.is_some() || crate::charselect::active() {
        vendor.close(&overlay.thread);
    }
    let _ = &mut taxis;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::taxi::Taxis;

    fn sample_offer(unique_id: u32, name: &str, buy_price: u32, sell_value: u32) -> VendorOffer {
        let ui_id = VENDOR_OFFER_ID_BASE | unique_id;
        VendorOffer {
            unique_id,
            ui_id,
            fqn: format!("itm.test.{name}"),
            item: ItemEntry {
                id: ui_id,
                name: name.into(),
                icon: "icn_chest".into(),
                quality: 3,
                item_rating: 10,
                armor_rating: 25,
                owner_id: super::super::PLAYER_ID as u32,
                equip_slot: Some(inventory_ui::SLOT_CHEST),
                stack_count: 1,
                is_consumable: false,
                weapon: None,
            },
            buy_price,
            currency_prices: Vec::new(),
            sell_value,
            armor_type: "Medium Armor".into(),
        }
    }

    fn open_session(offers: Vec<VendorOffer>) -> VendorSession {
        VendorSession {
            open: true,
            vendor_record: "npc.test.vendor".into(),
            vendor_name: "Test Vendor".into(),
            vendor_pos: [0, 0, 0],
            can_repair: true,
            offers,
            ..Default::default()
        }
    }

    #[test]
    fn a_vendor_waits_for_the_worker_that_reads_its_stock() {
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::time::{Duration, Instant};

        let shop = viewer::Npc {
            name: "shop".into(),
            record: "spn.shop".into(),
            position: [0, 0, 0],
            conversation: None,
            screen_name: None,
            phased_out: false,
            vendor_packages: vec!["pkg.vendor.b".into(), "pkg.vendor.a".into()],
            vendor_repair: false,
            encounter: None,
            stands: None,
        };
        let go_on = Arc::new(AtomicBool::new(false));
        let held_up = go_on.clone();
        let stock = viewer::loaders::pool().spawn(async move {
            while !held_up.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(1));
            }
            (vec![sample_offer(1, "Initiate Vest", 200, 40)], None)
        });
        let mut session = VendorSession {
            asked: Some(Asked {
                npc: shop.clone(),
                player_level: 3,
                stock: Some(stock),
            }),
            ..Default::default()
        };
        for _ in 0..3 {
            assert!(session.ready().is_none());
        }
        go_on.store(true, Ordering::SeqCst);
        let begun = Instant::now();
        let (npc, level) = loop {
            if let Some(ready) = session.ready() {
                break ready;
            }
            assert!(begun.elapsed() < Duration::from_secs(20));
            std::thread::sleep(Duration::from_millis(1));
        };
        assert_eq!((npc.record.as_str(), level), ("spn.shop", 3));
        assert!(session.ready().is_none(), "the window opens once");

        // The stock is kept for every vendor with these packages, whatever
        // their order is, and for this level.
        let mut same = shop;
        same.vendor_packages.reverse();
        assert_eq!(session.stock_cache[&stock_key(&same, 3)].len(), 1);
        assert!(!session.stock_cache.contains_key(&stock_key(&same, 4)));
    }

    #[test]
    fn buy_deducts_credits_adds_fresh_bag_item_and_rejects_poor_or_full() {
        let mut session = open_session(vec![
            sample_offer(1, "Initiate Vest", 200, 40),
            sample_offer(2, "Expensive Saber", 50_000, 500),
        ]);
        let mut inv = PlayerInventory::default();
        let mut taxis = Taxis::default();
        taxis.set_credits(1_000);
        let mut purse = Purse::default();

        // Buying an affordable offer deducts credits and inserts a fresh item.
        assert!(session.buy_offer(
            VENDOR_OFFER_ID_BASE | 1,
            1,
            -1,
            &mut inv,
            &mut taxis,
            &mut purse,
            None,
            None,
        ));
        assert_eq!(taxis.credits(), 800);
        assert_eq!(inv.bag_used(), 1);
        assert!(inv.dirty);
        let first_id = inv.bag[0].as_ref().unwrap().id;
        assert!(session.bought_this_session.contains_key(&first_id));

        // Buying the same offer again gets a distinct item ID (no stack merge).
        assert!(session.buy_offer(
            VENDOR_OFFER_ID_BASE | 1,
            1,
            -1,
            &mut inv,
            &mut taxis,
            &mut purse,
            None,
            None,
        ));
        assert_eq!(taxis.credits(), 600);
        assert_eq!(inv.bag_used(), 2);
        let second_id = inv.bag[1].as_ref().unwrap().id;
        assert_ne!(first_id, second_id);

        // Insufficient credits leaves credits and bag unchanged.
        assert!(!session.buy_offer(
            VENDOR_OFFER_ID_BASE | 2,
            2,
            -1,
            &mut inv,
            &mut taxis,
            &mut purse,
            None,
            None,
        ));
        assert_eq!(taxis.credits(), 600);
        assert_eq!(inv.bag_used(), 2);

        // Full bag leaves credits and bag unchanged.
        for slot in inv.bag.iter_mut().take(inv.bag_capacity) {
            slot.get_or_insert_with(ItemEntry::default);
        }
        assert!(!session.buy_offer(
            VENDOR_OFFER_ID_BASE | 1,
            1,
            -1,
            &mut inv,
            &mut taxis,
            &mut purse,
            None,
            None,
        ));
        assert_eq!(taxis.credits(), 600);
    }

    #[test]
    fn a_price_in_a_currency_is_paid_with_the_item_or_not_at_all() {
        let price = |amount| Price {
            currency: 56,
            amount,
            name: "Tech Fragments".into(),
        };
        let mut offer = sample_offer(1, "Tactical", 200, 40);
        offer.currency_prices = vec![price(50)];
        let mut session = open_session(vec![offer]);
        let mut inv = PlayerInventory::default();
        let mut taxis = Taxis::default();
        taxis.set_credits(1_000);
        let mut purse = super::super::currencies::test_purse(None);
        let buy = |session: &mut VendorSession,
                   inv: &mut PlayerInventory,
                   taxis: &mut Taxis,
                   purse: &mut Purse| {
            session.buy_offer(
                VENDOR_OFFER_ID_BASE | 1,
                1,
                -1,
                inv,
                taxis,
                purse,
                None,
                None,
            )
        };

        // Too few Tech Fragments.
        purse.earn(&[(56, 49)]).unwrap();
        assert!(!buy(&mut session, &mut inv, &mut taxis, &mut purse));
        assert_eq!((taxis.credits(), inv.bag_used()), (1_000, 0));
        assert!(purse.can_pay(&[price(49)]).is_ok());

        // A full bag.
        purse.earn(&[(56, 31)]).unwrap();
        for slot in &mut inv.bag {
            *slot = Some(ItemEntry::default());
        }
        assert!(!buy(&mut session, &mut inv, &mut taxis, &mut purse));
        assert_eq!(taxis.credits(), 1_000);
        assert!(purse.can_pay(&[price(80)]).is_ok());

        // Both prices are taken, and both come back with a refund.
        inv.bag[0] = None;
        assert!(buy(&mut session, &mut inv, &mut taxis, &mut purse));
        assert_eq!(taxis.credits(), 800);
        assert!(purse.can_pay(&[price(30)]).is_ok());
        assert!(purse.can_pay(&[price(31)]).is_err());
        let bought = inv.bag[0].as_ref().unwrap().id;
        assert!(session.sell_bag_item(bought, &mut inv, &mut taxis, &mut purse, None));
        assert_eq!(taxis.credits(), 1_000);
        assert!(purse.can_pay(&[price(80)]).is_ok());
    }

    #[test]
    fn sell_handles_stack_value_same_session_refund_and_buyback_cap() {
        let mut session = open_session(vec![sample_offer(1, "Refundable Vest", 300, 60)]);
        let mut inv = PlayerInventory::default();
        let mut taxis = Taxis::default();
        taxis.set_credits(1_000);
        let mut purse = Purse::default();

        // Buy item and sell it in the same session -> full 300 refund, no buyback.
        assert!(session.buy_offer(
            VENDOR_OFFER_ID_BASE | 1,
            1,
            -1,
            &mut inv,
            &mut taxis,
            &mut purse,
            None,
            None,
        ));
        assert_eq!(taxis.credits(), 700);
        let bought_id = inv.bag[0].as_ref().unwrap().id;
        assert!(session.sell_bag_item(bought_id, &mut inv, &mut taxis, &mut purse, None));
        assert_eq!(taxis.credits(), 1_000);
        assert!(inv.bag[0].is_none());
        assert!(session.buyback.is_empty());

        // Selling a pre-owned stacked item grants sell_value * stack_count and enters buyback.
        for i in 0..14 {
            let slot = inv
                .put_in_bag(
                    ItemEntry {
                        name: format!("Looted Item {i}"),
                        quality: 2,
                        item_rating: 8,
                        stack_count: 3,
                        ..Default::default()
                    },
                    Some(&format!("itm.loot.{i}")),
                )
                .unwrap();
            let id = inv.bag[slot as usize - 1].as_ref().unwrap().id;
            inv.set_item_meta(id, 25, String::new());
            let before = taxis.credits();
            assert!(session.sell_bag_item(id, &mut inv, &mut taxis, &mut purse, None));
            assert_eq!(taxis.credits(), before + 75);
        }
        assert_eq!(session.buyback.len(), MAX_BUYBACK);
        assert_eq!(session.buyback[0].item.name, "Looted Item 13");

        // Buying back slot 0 deducts price and restores item to bag.
        let before_bb = taxis.credits();
        assert!(
            session.buyback_item(VENDOR_BUYBACK_ID_BASE, -1, &mut inv, &mut taxis, None, None,)
        );
        assert_eq!(taxis.credits(), before_bb - 75);
        assert_eq!(session.buyback.len(), MAX_BUYBACK - 1);
        assert_eq!(inv.bag[0].as_ref().unwrap().name, "Looted Item 13");
        assert_eq!(inv.bag[0].as_ref().unwrap().stack_count, 3);
    }

    #[test]
    fn a_buyback_entry_keeps_its_name_when_others_come_and_go() {
        let entry = |id: u32| BuybackEntry {
            item: ItemEntry {
                id,
                ..Default::default()
            },
            record: None,
            price: 1,
            sell_value: 1,
            armor_type: String::new(),
        };
        let mut session = open_session(Vec::new());
        session.buyback = vec![entry(5), entry(9), entry(5)];
        let key = |s: &VendorSession, n| s.buyback_key(n).unwrap();
        assert_eq!(key(&session, 0), "5.1");
        assert_eq!(key(&session, 1), "9");
        assert_eq!(key(&session, 2), "5");
        assert!(session.buyback_key(3).is_none());
        // A sale puts a new entry first, and a purchase takes one out.
        session.buyback.insert(0, entry(7));
        assert_eq!(session.buyback_place("9"), Some(2));
        session.buyback.remove(1);
        assert_eq!(session.buyback_place("9"), Some(1));
        assert_eq!(session.buyback_place("5"), Some(2));
        assert_eq!(session.buyback_place("5.1"), None);
    }

    #[test]
    fn sell_junk_sells_only_cheap_items_and_keeps_gear() {
        let mut session = open_session(Vec::new());
        let mut inv = PlayerInventory::default();
        let mut taxis = Taxis::default();
        taxis.set_credits(500);
        let mut purse = Purse::default();

        let j1_slot = inv
            .put_in_bag(
                ItemEntry {
                    name: "Tattered Pelt".into(),
                    quality: QUALITY_CHEAP,
                    stack_count: 2,
                    ..Default::default()
                },
                Some("itm.loot.global.junk.beast.level_002"),
            )
            .unwrap();
        let j1_id = inv.bag[j1_slot as usize - 1].as_ref().unwrap().id;
        inv.set_item_meta(j1_id, 12, String::new());

        let gear_slot = inv
            .put_in_bag(
                ItemEntry {
                    name: "Knight Chest".into(),
                    quality: 3,
                    item_rating: 12,
                    stack_count: 1,
                    ..Default::default()
                },
                Some("itm.eq.random.chest"),
            )
            .unwrap();
        let gear_id = inv.bag[gear_slot as usize - 1].as_ref().unwrap().id;
        inv.set_item_meta(gear_id, 100, "Heavy Armor".into());

        let j2_slot = inv
            .put_in_bag(
                ItemEntry {
                    name: "Broken Circuit".into(),
                    quality: 0,
                    stack_count: 1,
                    ..Default::default()
                },
                Some("itm.loot.global.junk.droid.level_002"),
            )
            .unwrap();
        let j2_id = inv.bag[j2_slot as usize - 1].as_ref().unwrap().id;
        inv.set_item_meta(j2_id, 8, String::new());

        let sold = session.sell_junk(&mut inv, &mut taxis, &mut purse, None);
        assert_eq!(sold, 2);
        assert_eq!(taxis.credits(), 500 + 24 + 8);
        assert!(inv.bag[j1_slot as usize - 1].is_none());
        assert!(inv.bag[j2_slot as usize - 1].is_none());
        assert_eq!(
            inv.bag[gear_slot as usize - 1].as_ref().unwrap().id,
            gear_id
        );
        assert_eq!(session.buyback.len(), 2);
    }

    #[test]
    fn infers_specialty_stock_from_item_catalog_by_level_band() {
        use swtor_world::item_catalog::{ItemCatalog, ItemCatalogEntry, ItemCategory};

        let mut catalog = ItemCatalog::default();
        let mut add = |id: u64, fqn: &str, level: u16, cat: ItemCategory| {
            catalog.insert_entry(ItemCatalogEntry {
                id,
                fqn: fqn.into(),
                level,
                quality: 3,
                binding_rule: 2,
                value: 50,
                slot_types: Vec::new(),
                armor_spec: None,
                weapon_spec: None,
                appearance_spec: None,
                icon: String::new(),
                category: Some(cat),
                level_band: swtor_world::item_catalog::level_band(level),
                world_drop_eligible: true,
            });
        };
        add(1, "itm.medpac.field.level_007", 7, ItemCategory::MedpacStim);
        add(2, "itm.stim.might.level_007", 7, ItemCategory::MedpacStim);
        add(
            3,
            "itm.eq.random.chest.medium.premium.level_008",
            8,
            ItemCategory::Armor,
        );
        add(
            4,
            "itm.eq.random.blaster.premium.level_008",
            8,
            ItemCategory::Weapon,
        );
        add(
            5,
            "itm.mod.armoring.resolve.level_008",
            8,
            ItemCategory::ModEnhancement,
        );
        add(
            6,
            "itm.gift.courting.rank_1",
            8,
            ItemCategory::CompanionGift,
        );

        let med = prefilter_vendor_from_item_catalog(&catalog, &["pkg.vendor.medpac".into()], 8);
        assert_eq!(med, vec!["itm.medpac.field.level_007"]);

        let stim = prefilter_vendor_from_item_catalog(&catalog, &["pkg.vendor.stim".into()], 8);
        assert_eq!(stim, vec!["itm.stim.might.level_007"]);

        let mods = prefilter_vendor_from_item_catalog(&catalog, &["pkg.vendor.mod".into()], 8);
        assert_eq!(mods, vec!["itm.mod.armoring.resolve.level_008"]);

        let gifts = prefilter_vendor_from_item_catalog(&catalog, &["pkg.vendor.gift".into()], 8);
        assert_eq!(gifts, vec!["itm.gift.courting.rank_1"]);

        let general =
            prefilter_vendor_from_item_catalog(&catalog, &["pkg.vendor.general".into()], 8);
        assert!(general.len() >= 4);
    }

    #[test]
    fn repair_item_and_repair_all_deduct_credits_and_restore_durability() {
        let mut session = open_session(Vec::new());
        let mut inv = PlayerInventory::default();
        inv.equipped[inventory_ui::SLOT_CHEST as usize - 1] = Some(ItemEntry {
            id: 9001,
            name: "Guardian Chest".into(),
            quality: 3,
            item_rating: 20,
            equip_slot: Some(inventory_ui::SLOT_CHEST),
            ..Default::default()
        });
        inv.equipped[inventory_ui::SLOT_MAIN_HAND as usize - 1] = Some(ItemEntry {
            id: 9002,
            name: "Practice Lightsaber".into(),
            quality: 4,
            item_rating: 30,
            equip_slot: Some(inventory_ui::SLOT_MAIN_HAND),
            ..Default::default()
        });
        inv.damage_equipped_on_defeat(10);
        assert_eq!(inv.durability_of(9001), (90, 100));
        assert_eq!(inv.durability_of(9002), (90, 100));

        let chest_cost = inv.repair_cost_for(
            inv.equipped[inventory_ui::SLOT_CHEST as usize - 1]
                .as_ref()
                .unwrap(),
        );
        let saber_cost = inv.repair_cost_for(
            inv.equipped[inventory_ui::SLOT_MAIN_HAND as usize - 1]
                .as_ref()
                .unwrap(),
        );
        assert!(chest_cost > 0 && saber_cost > 0);
        assert_eq!(inv.total_repair_cost(), chest_cost + saber_cost);

        let mut taxis = Taxis::default();
        taxis.set_credits(5_000);
        assert!(session.repair_item(9001, &mut inv, &mut taxis, None));
        assert_eq!(inv.durability_of(9001), (100, 100));
        assert_eq!(inv.durability_of(9002), (90, 100));
        assert_eq!(taxis.credits(), 5_000 - i64::from(chest_cost));

        assert!(session.repair_all(&mut inv, &mut taxis, None));
        assert_eq!(inv.durability_of(9002), (100, 100));
        assert_eq!(inv.total_repair_cost(), 0);
        assert_eq!(
            taxis.credits(),
            5_000 - i64::from(chest_cost) - i64::from(saber_cost)
        );
    }
}
