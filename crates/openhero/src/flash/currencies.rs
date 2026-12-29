//! The character's currencies in play: reads the game's table, loads and saves
//! the amounts, puts earned currency items into them, and shows them in the
//! currency tab and in item tooltips.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use bevy::prelude::*;
use bevy::tasks::{AsyncComputeTaskPool, Task, block_on, poll_once};
use flash_hud::panels::CurrencyEntry;
use swtor_world::currencies::{
    Amounts, CREDITS, CREDITS_RECORD, Currency, CurrencyTable, Limit, Price, Spendable, Wallet,
    character_file, legacy_file, publish_spendable,
};

use super::inventory_ui::{self, PlayerInventory};
use super::vendor::emit_chat;
use crate::taxi::credits_text;

const GOOD: u32 = 0x66_CCFF;
const BAD: u32 = 0xFF_6666;
/// Seconds before a failed read or write is tried again.
const RETRY: i64 = 5;
/// Frames a payment waits before it is written. The bag is written in the
/// same frame it changes, so the bought item reaches the disk first. A crash
/// in between then costs the player nothing.
const PAYMENT_WAIT: u8 = 2;

/// A save slot replaced the character's files.
static RELOAD: AtomicBool = AtomicBool::new(false);

/// Reads the character's amounts again, after a save slot replaced them.
pub(crate) fn reload() {
    RELOAD.store(true, Ordering::Release);
}

/// The files of the character being played, with the text each one holds.
struct Files {
    character: (PathBuf, String),
    legacy: (PathBuf, String),
}

/// What the character can spend besides credits.
#[derive(Resource, Default)]
pub(crate) struct Purse {
    table: Option<Arc<CurrencyTable>>,
    /// The install was read, and it has no currency table.
    no_table: bool,
    wallet: Wallet,
    files: Option<Files>,
    /// The character being played.
    player: Option<u32>,
    /// Whose amounts these are, once they are read.
    owner: Option<Option<u32>>,
    /// The time in seconds since 1970.
    now: i64,
    /// The amounts are not written yet.
    dirty: bool,
    wait: u8,
    /// No read or write is tried before this time.
    retry_at: i64,
    /// What the HUD shows may be out of date.
    stale: bool,
    /// The rows last sent to the HUD.
    sent: Option<Vec<CurrencyEntry>>,
}

/// Lines for the player, each with its colour.
type Lines = Vec<(u32, String)>;

fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

/// "50 Tech Fragments", or several prices in a row.
pub(crate) fn prices_text(prices: &[Price]) -> String {
    prices
        .iter()
        .map(|p| format!("{} {}", credits_text(i64::from(p.amount)), p.name))
        .collect::<Vec<_>>()
        .join(" and ")
}

/// The whole price of an offer. Credits are left out when only currencies are
/// asked.
pub(crate) fn full_price_text(credits: u32, prices: &[Price]) -> String {
    let money = format!("{credits} credits");
    match (credits, prices.is_empty()) {
        (_, true) => money,
        (0, false) => prices_text(prices),
        _ => format!("{money} and {}", prices_text(prices)),
    }
}

impl Purse {
    /// Reads the amounts of `char_id` and of the legacy under `dir`.
    ///
    /// # Errors
    /// When a file is there and cannot be read. The purse stays closed then,
    /// so nothing is written over the amounts.
    fn open(&mut self, dir: Option<&Path>, char_id: &str) -> std::io::Result<()> {
        self.wallet = Wallet::default();
        self.files = None;
        self.stale = true;
        self.dirty = false;
        self.wait = 0;
        let Some(dir) = dir else { return Ok(()) };
        let mut read = |path: PathBuf| {
            let loaded = Amounts::load(&path)?;
            if loaded.recovered {
                warn!("currencies: {} was damaged", path.display());
                self.dirty = true;
            }
            // No text matches a damaged file, so it is written again.
            let text = (!loaded.recovered).then(|| loaded.amounts.to_text());
            std::io::Result::Ok((loaded.amounts, (path, text.unwrap_or_default())))
        };
        let (character, character_text) = read(character_file(dir, char_id))?;
        let (legacy, legacy_text) = read(legacy_file(dir))?;
        self.wallet = Wallet { character, legacy };
        self.files = Some(Files {
            character: character_text,
            legacy: legacy_text,
        });
        Ok(())
    }

    /// Takes over what another copy of the game wrote to the legacy's file
    /// since it was last read or written here. What was earned and spent here
    /// stays.
    fn join_legacy(&mut self) -> std::io::Result<()> {
        use std::io::ErrorKind;
        let Some(files) = &mut self.files else {
            return Ok(());
        };
        let (path, known) = &mut files.legacy;
        let on_disk = match std::fs::read_to_string(&*path) {
            Ok(text) => text,
            // A file that is gone or no text is written again.
            Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::InvalidData) => {
                return Ok(());
            }
            Err(e) => return Err(e),
        };
        if on_disk == *known {
            return Ok(());
        }
        if let (Some(base), Some(theirs)) =
            (Amounts::from_text(known), Amounts::from_text(&on_disk))
        {
            self.wallet.legacy = self.wallet.legacy.join(&base, &theirs, self.now);
            *known = on_disk;
            self.stale = true;
        }
        Ok(())
    }

    /// Writes the amounts that changed.
    fn save(&mut self) -> std::io::Result<()> {
        self.join_legacy()?;
        if let Some(files) = &mut self.files {
            for (amounts, (path, written)) in [
                (&self.wallet.legacy, &mut files.legacy),
                (&self.wallet.character, &mut files.character),
            ] {
                let text = amounts.to_text();
                if *written != text {
                    amounts.save(path)?;
                    *written = text;
                }
            }
        }
        self.dirty = false;
        self.wait = 0;
        Ok(())
    }

    /// The table, once the character's amounts are read too.
    fn ready(&self) -> Option<&Arc<CurrencyTable>> {
        self.table
            .as_ref()
            .filter(|_| self.owner == Some(self.player))
    }

    /// Whether the table and the character's amounts are read, or there is no
    /// table to wait for.
    pub(crate) fn is_settled(&self) -> bool {
        self.no_table || self.ready().is_some()
    }

    /// The currency an item is, by its record id. `None` as long as the
    /// currencies are not read, so the item goes to the bag. It is taken from
    /// there later.
    pub(crate) fn currency_of(&self, item: u64) -> Option<u32> {
        self.ready()?.by_item(item).map(|c| c.id)
    }

    /// Earns the given amounts and writes them at once. Returns what to tell
    /// the player.
    ///
    /// # Errors
    /// When they cannot be written. Nothing is earned then.
    pub(crate) fn earn(&mut self, gains: &[(u32, u32)]) -> std::io::Result<Lines> {
        let Some(table) = self.ready().cloned() else {
            return Ok(Vec::new());
        };
        self.stale = true;
        // Before the copy, so that taking the earning back leaves what
        // another copy of the game earned.
        self.join_legacy()?;
        let before = self.wallet.clone();
        let mut lines = Vec::new();
        for (id, amount) in gains {
            let Some(currency) = table.get(*id) else {
                continue;
            };
            let earned = self.wallet.earn(currency, *amount, self.now);
            if earned.got > 0 {
                let got = credits_text(i64::from(earned.got));
                lines.push((GOOD, format!("You received {got} {}.", currency.name)));
            }
            if let Some((lost, limit)) = earned.lost {
                lines.push((BAD, lost_line(currency, lost, limit)));
            }
        }
        if lines.is_empty() {
            return Ok(lines);
        }
        if super::saves_held() {
            self.dirty = true;
        } else if let Err(e) = self.save() {
            self.wallet = before;
            // One of the two files may hold the earning already.
            self.dirty = true;
            return Err(e);
        }
        Ok(lines)
    }

    /// Whether the player can pay `prices`, or why not.
    pub(crate) fn can_pay(&self, prices: &[Price]) -> Result<(), String> {
        if prices.is_empty() {
            return Ok(());
        }
        let Some(table) = self.ready() else {
            return Err("Your currencies are not loaded yet.".into());
        };
        self.wallet.can_pay(table, prices).map_err(|short| {
            format!(
                "You need {} {}, and you have {}.",
                credits_text(i64::from(short.need)),
                short.name,
                credits_text(i64::from(short.have))
            )
        })
    }

    /// Takes `prices`, or changes nothing and answers `false`.
    pub(crate) fn pay(&mut self, prices: &[Price]) -> bool {
        if prices.is_empty() {
            return true;
        }
        let Some(table) = self.ready().cloned() else {
            return false;
        };
        let paid = self.wallet.pay(&table, prices).is_ok();
        if paid {
            self.stale = true;
            self.dirty = true;
            self.wait = PAYMENT_WAIT;
        }
        paid
    }

    /// Takes up to `count` of the currency the item `record` stands for.
    /// Returns how many there were to take.
    pub(crate) fn take_item(&mut self, record: &str, count: u32) -> u32 {
        let Some(price) = self.ready().and_then(|table| {
            let currency = table
                .iter()
                .find(|c| c.record.eq_ignore_ascii_case(record))?;
            Some(Price {
                currency: currency.id,
                amount: count.min(self.wallet.amount(currency)),
                name: currency.name.clone(),
            })
        }) else {
            return 0;
        };
        let amount = price.amount;
        if amount > 0 && self.pay(&[price]) {
            amount
        } else {
            0
        }
    }

    /// Everything the character can spend, credits included.
    fn spendable(&self, credits: Option<i64>) -> Option<Vec<Spendable>> {
        let table = self.ready()?;
        let credits = credits.map(|amount| Spendable {
            id: CREDITS,
            record: CREDITS_RECORD.into(),
            amount,
        });
        Some(
            table
                .iter()
                .map(|c| Spendable {
                    id: c.id,
                    record: c.record.clone(),
                    amount: i64::from(self.wallet.amount(c)),
                })
                .chain(credits)
                .collect(),
        )
    }

    /// Gives a paid price back.
    pub(crate) fn refund(&mut self, prices: &[Price]) {
        if prices.is_empty() {
            return;
        }
        if let Some(table) = self.ready().cloned() {
            self.wallet.refund(&table, prices);
            self.stale = true;
            self.dirty = true;
        }
    }

    /// Takes the currency items out of the bag, as far as the limits have
    /// room. Loot, mail and rewards from before currencies were kept leave
    /// them there. Nothing is lost: what does not fit stays in the bag.
    fn take_from_bag(
        &mut self,
        inventory: &PlayerInventory,
    ) -> std::io::Result<(Vec<(String, u32)>, Lines)> {
        let Some(table) = self.ready().cloned() else {
            return Ok(Default::default());
        };
        let mut taken: Vec<(String, u32)> = Vec::new();
        let mut gains = Vec::new();
        for currency in table.iter() {
            let held = inventory
                .bag
                .iter()
                .flatten()
                .filter(|item| {
                    inventory
                        .item_records
                        .get(&item.id)
                        .is_some_and(|r| r.eq_ignore_ascii_case(&currency.record))
                })
                .map(|item| item.stack_count.max(1))
                .fold(0, u32::saturating_add);
            let fits = held.min(self.wallet.room(currency, self.now).0);
            if fits > 0 {
                taken.push((currency.record.clone(), fits));
                gains.push((currency.id, fits));
            }
        }
        if gains.is_empty() {
            return Ok(Default::default());
        }
        let lines = self.earn(&gains)?;
        Ok((taken, lines))
    }

    /// A row for every currency, for the currency tab and the tooltips. The
    /// movie lists a currency once the player has some of it. A currency that
    /// is spent afterwards stays in the list with an amount of 0 until the
    /// movie loads the tab again, so its row has to be sent too.
    fn rows(&self) -> Vec<CurrencyEntry> {
        let Some(table) = self.ready() else {
            return Vec::new();
        };
        table
            .iter()
            .map(|c| CurrencyEntry {
                id: hud_id(c),
                name: c.name.clone(),
                icon: c.icon.clone(),
                amount: self.wallet.amount(c),
                quality: c.quality,
                max_allowed: c.cap,
                max_weekly: c.weekly_cap.unwrap_or(0),
                current_weekly: self.wallet.earned_this_week(c, self.now),
                order: c.order,
                category: c.category,
                // The text table that names the categories is not known.
                category_label: String::new(),
                category_order: table.category_order(c),
                type_line: table.type_line(c).to_string(),
            })
            .collect()
    }
}

/// The HUD's id of a currency. The reward window gives an item the same id,
/// so the tooltip of a reward finds the currency.
fn hud_id(currency: &Currency) -> u32 {
    (currency.item as u32).max(1)
}

fn lost_line(currency: &Currency, lost: u32, limit: Limit) -> String {
    let (lost, name) = (credits_text(i64::from(lost)), &currency.name);
    match limit {
        Limit::Held(cap) => format!(
            "You lost {lost} {name}. You can hold at most {}.",
            credits_text(i64::from(cap))
        ),
        Limit::Weekly(cap) => format!(
            "You lost {lost} {name}. You can earn at most {} each week. \
             The week starts again on Tuesday at 12:00 UTC.",
            credits_text(i64::from(cap))
        ),
    }
}

/// Reading the table, off the main thread and once a run.
#[derive(Default)]
pub(super) enum Reading {
    #[default]
    Waiting,
    Running(Task<Option<CurrencyTable>>),
    Done,
}

pub(super) fn sync(
    overlay: Option<ResMut<super::Overlay>>,
    mut purse: ResMut<Purse>,
    mut inventory: ResMut<PlayerInventory>,
    install: Option<Res<viewer::SharedInstall>>,
    catalog: Option<Res<viewer::SharedCatalog>>,
    taxis: Option<Res<crate::taxi::Taxis>>,
    mut reading: Local<Reading>,
    mut looked_at: Local<i64>,
    mut told_credits: Local<Option<i64>>,
) {
    let purse = &mut *purse;
    let mut overlay = overlay;
    match &mut *reading {
        Reading::Waiting => {
            if let (Some(install), Some(catalog)) = (&install, &catalog) {
                let (install, catalog) = (install.0.clone(), catalog.0.clone());
                *reading = Reading::Running(
                    AsyncComputeTaskPool::get()
                        .spawn(async move { CurrencyTable::load(&install, &catalog, "en-us") }),
                );
            }
        }
        Reading::Running(task) => {
            if let Some(table) = block_on(poll_once(task)) {
                if table.is_none() {
                    warn!("currencies: the install has no currency table");
                }
                purse.no_table = table.is_none();
                purse.table = table.map(Arc::new);
                purse.stale = true;
                *reading = Reading::Done;
            }
        }
        Reading::Done => {}
    }

    purse.now = unix_now();
    let may_try = purse.now >= purse.retry_at || purse.retry_at > purse.now + RETRY;
    let toon = crate::story::current_toon();
    purse.player = toon;
    if may_try && RELOAD.swap(false, Ordering::AcqRel) {
        // The character's file is the slot's now. The legacy's is not part of
        // a slot, so what is unwritten of it still has to be.
        if let Some(files) = &mut purse.files {
            files.character.1 = purse.wallet.character.to_text();
        }
        if purse.dirty
            && let Err(e) = purse.save()
        {
            warn!("currencies: the legacy's amounts were not saved: {e}");
            purse.retry_at = purse.now + RETRY;
            reload();
            return;
        }
        purse.owner = None;
    }
    if purse.owner != Some(toon) && may_try {
        let saved = if purse.owner.is_some() && purse.dirty {
            purse.save()
        } else {
            Ok(())
        };
        let char_id = toon.map_or_else(
            || swtor_world::save::DEFAULT_CHAR_ID.to_string(),
            |id| id.to_string(),
        );
        let opened = saved.and_then(|()| {
            purse.owner = None;
            purse.open(input::settings_dir().as_deref(), &char_id)
        });
        match opened {
            Ok(()) => purse.owner = Some(toon),
            Err(e) => {
                warn!("currencies: the amounts cannot be read or written: {e}");
                purse.retry_at = purse.now + RETRY;
            }
        }
    }
    if purse.owner != Some(toon) {
        publish_spendable(None);
        return;
    }

    let thread = overlay.as_deref().filter(|o| o.shown).map(|o| &o.thread);
    let next_second = *looked_at != purse.now;
    *looked_at = purse.now;
    if next_second {
        purse.stale = true;
        purse.dirty |= purse.wallet.set_clock(purse.now);
        // Only the bag of the character these amounts belong to.
        if may_try
            && thread.is_some()
            && inventory.seeded_key() == Some(inventory_ui::seed_key().as_str())
        {
            match purse.take_from_bag(&inventory) {
                Ok((taken, lines)) => {
                    for (record, count) in taken {
                        inventory.remove_count(&record, count);
                    }
                    for (colour, line) in lines {
                        emit_chat(thread, colour, line);
                    }
                }
                Err(e) => {
                    warn!("currencies: the amounts were not saved: {e}");
                    purse.retry_at = purse.now + RETRY;
                }
            }
        }
    }

    if purse.dirty && !super::saves_held() {
        if purse.wait > 0 {
            purse.wait -= 1;
        } else if may_try && let Err(e) = purse.save() {
            warn!("currencies: the amounts were not saved: {e}");
            purse.retry_at = purse.now + RETRY;
            let line = "Your currencies could not be saved. The game will try again.";
            emit_chat(thread, BAD, line.into());
        }
    }

    let credits = taxis.as_deref().map(crate::taxi::Taxis::credits);
    if next_second || purse.stale || *told_credits != credits {
        *told_credits = credits;
        publish_spendable(purse.spendable(credits));
    }

    let Some(overlay) = overlay.as_deref_mut() else {
        return;
    };
    if !overlay.inventory_init_sent {
        // A new HUD has not been told anything yet.
        purse.sent = None;
        return;
    }
    if purse.sent.is_some() && !std::mem::take(&mut purse.stale) {
        return;
    }
    let rows = purse.rows();
    if purse.sent.as_ref() != Some(&rows) {
        overlay.currencies = rows.iter().filter(|r| r.amount > 0).cloned().collect();
        overlay.thread.set_currencies(rows.clone());
        purse.sent = Some(rows);
    }
}

/// A purse with two currencies, kept under `dir`, for tests.
#[cfg(test)]
pub(crate) fn test_purse(dir: Option<&Path>) -> Purse {
    let currency = |id: u32, name: &str, cap, weekly_cap, legacy| Currency {
        id,
        item: 0xe000_0000_0000_0000 | u64::from(id),
        record: format!("itm.test.currency_{id}"),
        name: name.into(),
        cap,
        weekly_cap,
        legacy,
        category: 1,
        order: id,
        ..Default::default()
    };
    let mut purse = Purse {
        table: Some(Arc::new(CurrencyTable::from_list(vec![
            currency(56, "Tech Fragments", 11_000, None, true),
            currency(64, "Relics of Ossus", 1_000, Some(250), false),
        ]))),
        // Tuesday the sixth of January 2026, 12:00 UTC.
        now: 1_767_700_800,
        ..Default::default()
    };
    purse.open(dir, "7").expect("open the purse");
    purse.player = Some(7);
    purse.owner = Some(Some(7));
    purse
}

#[cfg(test)]
mod tests {
    use super::*;
    use flash_hud::panels::ItemEntry;

    fn folder(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("openhero-purse-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    fn row(purse: &Purse, name: &str) -> CurrencyEntry {
        purse.rows().into_iter().find(|r| r.name == name).unwrap()
    }

    fn price(currency: u32, amount: u32, name: &str) -> Price {
        Price {
            currency,
            amount,
            name: name.into(),
        }
    }

    #[test]
    fn a_script_takes_a_currency_from_the_purse() {
        let mut purse = test_purse(None);
        purse.earn(&[(56, 300)]).unwrap();
        assert_eq!(purse.take_item("itm.test.currency_56", 200), 200);
        assert_eq!(purse.take_item("ITM.test.currency_56", 200), 100);
        assert_eq!(purse.take_item("itm.test.currency_56", 200), 0);
        assert_eq!(purse.take_item("itm.other", 1), 0);
        let held = purse.spendable(Some(1_600)).unwrap();
        assert!(
            held.iter()
                .any(|c| c.record == CREDITS_RECORD && c.amount == 1_600)
        );
    }

    #[test]
    fn a_currency_is_earned_saved_loaded_shown_and_spent() {
        let dir = folder("round");
        let mut purse = test_purse(Some(&dir));
        assert_eq!(
            row(&purse, "Tech Fragments").amount,
            0,
            "no amount to begin with"
        );
        let lines = purse.earn(&[(56, 300), (64, 40)]).unwrap();
        assert_eq!(lines[0].1, "You received 300 Tech Fragments.");

        let mut purse = test_purse(Some(&dir));
        let relics = row(&purse, "Relics of Ossus");
        assert_eq!((relics.amount, relics.max_allowed), (40, 1_000));
        assert_eq!((relics.current_weekly, relics.max_weekly), (40, 250));
        let mut values = Vec::new();
        relics.push_values(&mut values);
        assert_eq!(values.len(), 16);

        let cost = [
            price(56, 100, "Tech Fragments"),
            price(64, 40, "Relics of Ossus"),
        ];
        assert!(purse.pay(&cost));
        purse.save().unwrap();
        let mut purse = test_purse(Some(&dir));
        assert_eq!(row(&purse, "Tech Fragments").amount, 200);
        assert_eq!(row(&purse, "Relics of Ossus").amount, 0);
        assert_eq!(row(&purse, "Relics of Ossus").current_weekly, 40);
        assert!(!purse.pay(&cost));
        assert_eq!(
            purse.can_pay(&cost).unwrap_err(),
            "You need 40 Relics of Ossus, and you have 0."
        );
        assert_eq!(row(&purse, "Tech Fragments").amount, 200);

        // Another character of the legacy shares only the legacy's amounts.
        purse.open(Some(&dir), "8").unwrap();
        assert_eq!(row(&purse, "Tech Fragments").amount, 200);
        assert_eq!(row(&purse, "Relics of Ossus").current_weekly, 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn two_copies_of_the_game_keep_both_earnings_of_the_legacy() {
        let dir = folder("two-copies");
        let mut here = test_purse(Some(&dir));
        let mut there = test_purse(Some(&dir));
        here.earn(&[(56, 100)]).unwrap();
        there.earn(&[(56, 30)]).unwrap();
        assert_eq!(row(&there, "Tech Fragments").amount, 130);
        assert!(here.pay(&[price(56, 40, "Tech Fragments")]));
        here.save().unwrap();
        assert_eq!(row(&here, "Tech Fragments").amount, 90);
        assert_eq!(row(&test_purse(Some(&dir)), "Tech Fragments").amount, 90);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_purse_is_settled_once_there_is_nothing_to_wait_for() {
        assert!(!Purse::default().is_settled());
        let none = Purse {
            no_table: true,
            ..Default::default()
        };
        assert!(none.is_settled());
        let mut purse = test_purse(None);
        assert!(purse.is_settled());
        purse.player = Some(8);
        assert!(!purse.is_settled(), "another character's amounts");
    }

    #[test]
    fn the_player_is_told_what_a_limit_took() {
        let mut purse = test_purse(None);
        let lines = purse.earn(&[(64, 300)]).unwrap();
        assert_eq!(lines[0].1, "You received 250 Relics of Ossus.");
        assert!(lines[1].1.starts_with("You lost 50 Relics of Ossus."));
        purse.now += 7 * 86_400;
        assert_eq!(purse.earn(&[(64, 10)]).unwrap().len(), 1);
        assert_eq!(row(&purse, "Relics of Ossus").current_weekly, 10);
    }

    #[test]
    fn an_earning_that_cannot_be_written_changes_nothing() {
        let dir = folder("blocked");
        let mut purse = test_purse(Some(&dir));
        // A file where the character's folder belongs makes the write fail.
        let saves = swtor_world::save::saves_dir(&dir);
        std::fs::create_dir_all(&saves).unwrap();
        std::fs::write(saves.join("7"), "in the way").unwrap();
        assert!(purse.earn(&[(56, 5), (64, 5)]).is_err());
        assert_eq!(row(&purse, "Tech Fragments").amount, 0);
        assert_eq!(row(&purse, "Relics of Ossus").amount, 0);
        // The next write also takes back what reached the legacy's file.
        std::fs::remove_file(saves.join("7")).unwrap();
        assert!(purse.dirty);
        purse.save().unwrap();
        assert_eq!(row(&test_purse(Some(&dir)), "Tech Fragments").amount, 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn currency_items_leave_the_bag_as_far_as_they_fit() {
        let mut purse = test_purse(None);
        let mut bag = PlayerInventory::default();
        for (record, count) in [("itm.test.currency_64", 300), ("itm.test.medpac", 3)] {
            let item = ItemEntry {
                stack_count: count,
                ..Default::default()
            };
            bag.put_in_bag(item, Some(record)).unwrap();
        }
        let (taken, lines) = purse.take_from_bag(&bag).unwrap();
        assert_eq!(taken, [("itm.test.currency_64".to_string(), 250)]);
        assert_eq!(lines.len(), 1, "nothing is lost");
        for (record, count) in taken {
            bag.remove_count(&record, count);
        }
        let left: Vec<u32> = bag.bag.iter().flatten().map(|i| i.stack_count).collect();
        assert_eq!(left, [50, 3]);
        assert!(purse.take_from_bag(&bag).unwrap().0.is_empty());
    }

    #[test]
    fn an_offers_price_is_written_out() {
        let tech = [price(56, 1_500, "Tech Fragments")];
        assert_eq!(full_price_text(200, &[]), "200 credits");
        assert_eq!(full_price_text(0, &tech), "1,500 Tech Fragments");
        assert_eq!(
            full_price_text(200, &tech),
            "200 credits and 1,500 Tech Fragments"
        );
    }
}
