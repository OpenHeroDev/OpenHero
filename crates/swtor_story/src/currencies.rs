//! The game's currencies, how many of each a character and their legacy hold,
//! and the files that keep the amounts.
//!
//! `chrCurrencyTablePrototype` lists every currency: the item that gives its
//! name and icon, the most a player can hold, the most they can earn in one
//! week, and whether each character has their own or the legacy shares it.
//! Credits are in the table too. They are left out here, because the
//! character's save already keeps them.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use fmt_swtor::gom::fields::{Fields, Value};
use swtor_world::catalog::{PrototypeCatalog, as_id, field, object_field};

use crate::quest_resets::Interval;
use crate::save;

const TABLE: &str = "chrCurrencyTablePrototype";
/// Currency id to its row.
const ROWS: u64 = 0x4000_0030_676b_dbe5;
const ROW_ITEM: u64 = 0x4000_0030_676b_dbe7;
const ROW_ORDER: u64 = 0x4000_0030_676b_dbe8;
const ROW_CAP: u64 = 0x4000_0030_676b_dbeb;
const ROW_CATEGORY: u64 = 0x4000_0035_0ca6_9ba6;
const ROW_WEEKLY_CAP: u64 = 0x4000_0040_e48c_af43;
/// 2 for a currency the legacy shares. A character's own names no wallet.
const ROW_WALLET: u64 = 0x4000_0044_0d01_ecd1;
const LEGACY_WALLET: i64 = 2;

const CATEGORIES: &str = "chrCurrencyCategoryTablePrototype";
/// Category id to its row.
const CATEGORY_ROWS: u64 = 0x4000_0035_0ca6_9ba4;
const CATEGORY_ORDER: u64 = 0x4000_0035_0ca6_9ba2;

/// The id of credits in the table.
pub const CREDITS: u32 = 1;

/// Lines of `str.gui.tooltips`: "Currency Type: <<1>>", "Legacy" and
/// "Character".
const TYPE_LINE: u32 = 807;
const TYPE_LEGACY: u32 = 808;
const TYPE_CHARACTER: u32 = 809;

/// Weekly limits start again on Tuesday. [`Interval`] adds the time of day,
/// 12:00 UTC. Sunday is the lowest bit.
const WEEK: Interval = Interval {
    resets: 1 << 2,
    playable: 0x7f,
};

/// One currency of the install.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Currency {
    pub id: u32,
    /// Its `itm.` record, by id and by name.
    pub item: u64,
    pub record: String,
    pub name: String,
    pub icon: String,
    pub quality: u32,
    /// The most a player can hold.
    pub cap: u32,
    /// The most a player can earn in one week, when there is a limit.
    pub weekly_cap: Option<u32>,
    /// The legacy shares it. Otherwise each character has their own.
    pub legacy: bool,
    pub category: u32,
    /// Its place inside its category.
    pub order: u32,
}

/// Every currency but credits.
#[derive(Debug, Clone, Default)]
pub struct CurrencyTable {
    list: Vec<Currency>,
    /// Category id to its place in the currency tab.
    category_order: HashMap<u32, u32>,
    /// The tooltip line of a character's own currency and of a shared one.
    type_lines: [String; 2],
}

fn number(value: Option<&Value>) -> Option<u32> {
    match value? {
        Value::Int(n) | Value::Enum(n) => u32::try_from(*n).ok(),
        _ => None,
    }
}

/// The id and the row of every entry of a table.
fn rows(fields: &Fields, id: u64) -> impl Iterator<Item = (u32, &Value)> {
    let entries = match field(fields, id) {
        Some(Value::Map(entries)) => entries.as_slice(),
        _ => &[],
    };
    entries
        .iter()
        .filter_map(|(key, row)| Some((number(Some(key))?, row)))
}

impl CurrencyTable {
    /// The table's numbers. The items' names and icons are still missing.
    fn read(table: &Fields, categories: Option<&Fields>) -> Self {
        let list = rows(table, ROWS)
            .filter(|(id, _)| *id != CREDITS)
            .filter_map(|(id, row)| {
                Some(Currency {
                    id,
                    item: as_id(object_field(row, ROW_ITEM)?)?,
                    cap: number(object_field(row, ROW_CAP)).unwrap_or(u32::MAX),
                    weekly_cap: number(object_field(row, ROW_WEEKLY_CAP)).filter(|n| *n > 0),
                    legacy: matches!(
                        object_field(row, ROW_WALLET),
                        Some(Value::Int(LEGACY_WALLET) | Value::Enum(LEGACY_WALLET))
                    ),
                    category: number(object_field(row, ROW_CATEGORY)).unwrap_or(0),
                    order: number(object_field(row, ROW_ORDER)).unwrap_or(0),
                    ..Default::default()
                })
            })
            .collect();
        let category_order = categories
            .into_iter()
            .flat_map(|f| rows(f, CATEGORY_ROWS))
            .filter_map(|(id, row)| Some((id, number(object_field(row, CATEGORY_ORDER))?)))
            .collect();
        CurrencyTable {
            list,
            category_order,
            type_lines: Default::default(),
        }
    }

    /// Reads the table and its items' names in `lang`. A currency whose item
    /// is not in the install is left out, because it has no name to show.
    /// `None` when the install has no table.
    pub fn load(
        install: &tor_vfs::Install,
        catalog: &PrototypeCatalog,
        lang: &str,
    ) -> Option<Self> {
        let table = catalog.fields_by_name(install, TABLE).ok()?;
        let categories = catalog.fields_by_name(install, CATEGORIES).ok();
        let mut out = Self::read(&table, categories.as_ref());
        let items: Vec<u64> = out.list.iter().map(|c| c.item).collect();
        let looks = crate::quest_rewards::item_looks(install, catalog, &items, lang);
        out.list.retain_mut(|c| {
            let Some(look) = looks.get(&c.item).filter(|l| !l.name.is_empty()) else {
                return false;
            };
            let Ok((record, _)) = catalog.fields_and_name_by_id(install, c.item) else {
                return false;
            };
            c.record = record;
            c.name = look.name.clone();
            c.icon = look.icon.clone();
            c.quality = look.quality;
            true
        });
        let bytes = install
            .read(&fmt_swtor::stb::path(lang, "gui.tooltips"))
            .and_then(Result::ok);
        let lines = bytes
            .as_deref()
            .and_then(|b| fmt_swtor::stb::read(b).ok())
            .unwrap_or_default();
        let text = |id: u32, or: &str| {
            lines
                .iter()
                .find(|e| e.id as u32 == id)
                .map_or_else(|| or.to_string(), |e| e.text.to_string())
        };
        let line = text(TYPE_LINE, "Currency Type: <<1>>");
        out.type_lines = [(TYPE_CHARACTER, "Character"), (TYPE_LEGACY, "Legacy")]
            .map(|(id, or)| line.replace("<<1>>", &text(id, or)));
        Some(out)
    }

    pub fn from_list(list: Vec<Currency>) -> Self {
        CurrencyTable {
            list,
            ..Default::default()
        }
    }

    pub fn iter(&self) -> impl Iterator<Item = &Currency> {
        self.list.iter()
    }

    pub fn get(&self, id: u32) -> Option<&Currency> {
        self.list.iter().find(|c| c.id == id)
    }

    /// The currency an item is, by the item's record id.
    pub fn by_item(&self, item: u64) -> Option<&Currency> {
        self.list.iter().find(|c| c.item == item)
    }

    /// The place of the currency's category in the currency tab.
    pub fn category_order(&self, currency: &Currency) -> u32 {
        self.category_order
            .get(&currency.category)
            .copied()
            .unwrap_or(currency.category)
    }

    /// The tooltip line that says whose the currency is.
    pub fn type_line(&self, currency: &Currency) -> &str {
        &self.type_lines[usize::from(currency.legacy)]
    }
}

/// What was earned of a currency since the last weekly reset.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
struct Week {
    earned: u32,
    /// When the last of it was earned, in seconds since 1970.
    at: i64,
    /// The earliest time the clock has shown since it fell behind `at`.
    behind: Option<i64>,
}

impl Week {
    /// What still counts at `now`. A time ahead of the clock means the clock
    /// was moved backwards. As for missions, it then counts until one whole
    /// week has passed on the clock as it now runs.
    fn counts(&self, now: i64) -> u32 {
        let Some(week) = WEEK.period(now) else {
            return 0;
        };
        let counts = if self.at > now {
            now - self.behind.unwrap_or(now) < week.length
        } else {
            self.at >= week.start
        };
        if counts { self.earned } else { 0 }
    }

    fn add(&mut self, amount: u32, now: i64) {
        if self.counts(now) == 0 {
            *self = Week {
                earned: amount,
                at: now,
                behind: None,
            };
            return;
        }
        self.earned = self.earned.saturating_add(amount);
        // A time ahead of the clock stays, so the wait it began goes on.
        self.at = self.at.max(now);
    }

    /// Notes that the clock fell behind, or caught up. Answers whether that
    /// changed what has to be saved.
    fn set_clock(&mut self, now: i64) -> bool {
        let behind = (self.at > now).then(|| self.behind.map_or(now, |b| b.min(now)));
        std::mem::replace(&mut self.behind, behind) != behind
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
struct Held {
    amount: u32,
    week: Week,
}

/// The amounts one character, or one legacy, holds. An id the install no
/// longer knows keeps its amount.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Amounts(BTreeMap<u32, Held>);

/// Amounts read from disk.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Loaded {
    pub amounts: Amounts,
    /// The file was damaged. The amounts come from its backup, or from the
    /// lines that could still be read.
    pub recovered: bool,
}

fn beside(path: &Path, ending: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(ending);
    name.into()
}

impl Amounts {
    /// One line for each currency: its id, the amount, what was earned this
    /// week, when, and the clock's time since it fell behind or a dash. The
    /// last line holds the count, so a file that was cut short is noticed.
    pub fn to_text(&self) -> String {
        let mut out = format!("schema_version = {}\n", save::SCHEMA_VERSION);
        for (id, held) in &self.0 {
            let Week { earned, at, behind } = held.week;
            let behind = behind.map_or_else(|| "-".to_string(), |b| b.to_string());
            out.push_str(&format!(
                "currency {id} {} {earned} {at} {behind}\n",
                held.amount
            ));
        }
        out.push_str(&format!("end {}\n", self.0.len()));
        out
    }

    fn line(line: &str) -> Option<(u32, Held)> {
        let mut words = line.strip_prefix("currency ")?.split_whitespace();
        let id = words.next()?.parse().ok()?;
        let amount = words.next()?.parse().ok()?;
        let earned = words.next()?.parse().ok()?;
        let at = words.next()?.parse().ok()?;
        let behind = match words.next()? {
            "-" => None,
            time => Some(time.parse().ok()?),
        };
        let week = Week { earned, at, behind };
        words
            .next()
            .is_none()
            .then_some((id, Held { amount, week }))
    }

    /// Every line that can be read, for a damaged file.
    fn readable(text: &str) -> Self {
        Amounts(text.lines().filter_map(Self::line).collect())
    }

    /// `None` unless the text is whole and of a version this can read.
    pub fn from_text(text: &str) -> Option<Self> {
        let mut lines = text.lines();
        let version = lines.next()?.strip_prefix("schema_version = ")?;
        if version.trim().parse() != Ok(save::SCHEMA_VERSION) {
            return None;
        }
        let mut out = BTreeMap::new();
        for line in lines.by_ref() {
            if let Some(count) = line.strip_prefix("end ") {
                return (count.trim().parse() == Ok(out.len())).then_some(Amounts(out));
            }
            let (id, held) = Self::line(line)?;
            out.insert(id, held);
        }
        None
    }

    /// Reads the amounts at `path`. A save from before currencies were kept
    /// has no file and holds nothing. A damaged file is copied aside, and the
    /// backup is read in its place.
    ///
    /// # Errors
    /// When the file is there and cannot be read. The amounts are unknown
    /// then, so nothing may be written over them.
    pub fn load(path: &Path) -> std::io::Result<Loaded> {
        let bytes = match std::fs::read(path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Loaded::default()),
            Err(e) => return Err(e),
        };
        let text = String::from_utf8_lossy(&bytes);
        if let Some(amounts) = Self::from_text(&text) {
            return Ok(Loaded {
                amounts,
                recovered: false,
            });
        }
        save::atomic_write(&beside(path, ".damaged"), &bytes)?;
        let backup = std::fs::read_to_string(beside(path, ".bak"))
            .ok()
            .and_then(|text| Self::from_text(&text));
        Ok(Loaded {
            amounts: backup.unwrap_or_else(|| Self::readable(&text)),
            recovered: true,
        })
    }

    /// These amounts together with what another copy of the game wrote.
    /// `base` is what the file held when these amounts were last read or
    /// written, and `on_disk` is what it holds now. What was earned and spent
    /// here since then is applied to `on_disk`.
    pub fn join(&self, base: &Self, on_disk: &Self, now: i64) -> Self {
        let mut out = on_disk.clone();
        for (id, mine) in &self.0 {
            let before = base.0.get(id).copied().unwrap_or_default();
            let held = out.0.entry(*id).or_default();
            let change = i64::from(mine.amount) - i64::from(before.amount);
            held.amount = (i64::from(held.amount) + change).clamp(0, i64::from(u32::MAX)) as u32;
            let earned = mine
                .week
                .counts(now)
                .saturating_sub(before.week.counts(now));
            if earned > 0 {
                held.week.add(earned, now);
            }
        }
        out
    }

    /// Writes the amounts. The amounts of the write before stay in a backup,
    /// which reaches the disk before the file is replaced.
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Ok(old) = std::fs::read_to_string(path)
            && Self::from_text(&old).is_some()
        {
            let backup = beside(path, ".bak");
            save::atomic_write_str(&backup, &old)?;
            std::fs::OpenOptions::new()
                .write(true)
                .open(&backup)?
                .sync_all()?;
        }
        save::atomic_write_str(path, &self.to_text())
    }
}

/// Where a character's own amounts are kept.
pub fn character_file(settings_dir: &Path, char_id: &str) -> PathBuf {
    save::char_dir(settings_dir, char_id).join("currencies.txt")
}

/// Where the amounts the legacy shares are kept.
pub fn legacy_file(settings_dir: &Path) -> PathBuf {
    save::legacy_dir(settings_dir).join("currencies.txt")
}

/// Which limit held an earning back.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Limit {
    /// The most a player can hold.
    Held(u32),
    /// The most a player can earn in one week.
    Weekly(u32),
}

/// What became of an earning.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Earned {
    pub got: u32,
    /// What did not fit, and the limit it met.
    pub lost: Option<(u32, Limit)>,
}

/// What the played character can spend now, for the tests of scripts.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Spendable {
    /// The currency's number. Credits are number 1.
    pub id: u32,
    /// Its `itm.*` record.
    pub record: String,
    pub amount: i64,
}

/// The item that stands for credits in scripts.
pub const CREDITS_RECORD: &str = "itm.cash_drop";

static SPENDABLE: std::sync::Mutex<Option<Vec<Spendable>>> = std::sync::Mutex::new(None);

/// Tells the scripts what the character can spend. `None` while the amounts
/// are not read.
pub fn publish_spendable(now: Option<Vec<Spendable>>) {
    if let Ok(mut held) = SPENDABLE.lock() {
        *held = now;
    }
}

/// What the character can spend, or `None` while it is not known.
pub fn spendable() -> Option<Vec<Spendable>> {
    SPENDABLE.lock().ok()?.clone()
}

/// An amount of one currency that something costs.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Price {
    pub currency: u32,
    pub amount: u32,
    pub name: String,
}

/// A price the player cannot pay.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Short {
    pub name: String,
    pub need: u32,
    pub have: u32,
}

/// What a character can spend: their own amounts and their legacy's.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Wallet {
    pub character: Amounts,
    pub legacy: Amounts,
}

impl Wallet {
    fn side(&self, currency: &Currency) -> &Amounts {
        if currency.legacy {
            &self.legacy
        } else {
            &self.character
        }
    }

    fn held(&self, currency: &Currency) -> Held {
        self.side(currency)
            .0
            .get(&currency.id)
            .copied()
            .unwrap_or_default()
    }

    fn held_mut(&mut self, currency: &Currency) -> &mut Held {
        let side = if currency.legacy {
            &mut self.legacy
        } else {
            &mut self.character
        };
        side.0.entry(currency.id).or_default()
    }

    pub fn amount(&self, currency: &Currency) -> u32 {
        self.held(currency).amount
    }

    /// How much of it was earned since the last weekly reset.
    pub fn earned_this_week(&self, currency: &Currency, now: i64) -> u32 {
        self.held(currency).week.counts(now)
    }

    /// How much more the player can earn at `now`, and the limit that says so.
    pub fn room(&self, currency: &Currency, now: i64) -> (u32, Limit) {
        let held = self.held(currency);
        let room = currency.cap.saturating_sub(held.amount);
        match currency.weekly_cap {
            Some(cap) if cap.saturating_sub(held.week.counts(now)) < room => (
                cap.saturating_sub(held.week.counts(now)),
                Limit::Weekly(cap),
            ),
            _ => (room, Limit::Held(currency.cap)),
        }
    }

    /// Adds what fits under the limits.
    pub fn earn(&mut self, currency: &Currency, amount: u32, now: i64) -> Earned {
        let (room, limit) = self.room(currency, now);
        let got = amount.min(room);
        if got > 0 {
            let held = self.held_mut(currency);
            held.amount += got;
            held.week.add(got, now);
        }
        Earned {
            got,
            lost: (got < amount).then_some((amount - got, limit)),
        }
    }

    /// Whether every price can be paid at once. Two prices in the same
    /// currency add up.
    pub fn can_pay(&self, table: &CurrencyTable, prices: &[Price]) -> Result<(), Short> {
        let mut total: BTreeMap<u32, (u32, &str)> = BTreeMap::new();
        for price in prices {
            let entry = total
                .entry(price.currency)
                .or_insert((0, price.name.as_str()));
            entry.0 = entry.0.saturating_add(price.amount);
        }
        for (id, (need, name)) in total {
            let have = table.get(id).map_or(0, |c| self.amount(c));
            if have < need {
                return Err(Short {
                    name: name.to_string(),
                    need,
                    have,
                });
            }
        }
        Ok(())
    }

    /// Takes every price, or none of them.
    pub fn pay(&mut self, table: &CurrencyTable, prices: &[Price]) -> Result<(), Short> {
        self.can_pay(table, prices)?;
        for price in prices {
            if let Some(currency) = table.get(price.currency) {
                self.held_mut(currency).amount -= price.amount;
            }
        }
        Ok(())
    }

    /// Gives a paid price back. It is no earning, so no limit holds it back
    /// and it does not count for the week.
    pub fn refund(&mut self, table: &CurrencyTable, prices: &[Price]) {
        for price in prices {
            if let Some(currency) = table.get(price.currency) {
                let held = self.held_mut(currency);
                held.amount = held.amount.saturating_add(price.amount);
            }
        }
    }

    /// Tells the wallet the time. Answers whether it has to be saved, because
    /// the clock moved backwards or caught up again.
    pub fn set_clock(&mut self, now: i64) -> bool {
        let mut changed = false;
        for held in self
            .character
            .0
            .values_mut()
            .chain(self.legacy.0.values_mut())
        {
            changed |= held.week.set_clock(now);
        }
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: i64 = 86_400;
    /// Tuesday the sixth of January 2026, 12:00 UTC.
    const RESET: i64 = 1_767_700_800;

    fn table() -> CurrencyTable {
        CurrencyTable::from_list(vec![
            Currency {
                id: 56,
                item: 0xe000_0000_0000_0056,
                name: "Tech Fragments".into(),
                cap: 11_000,
                legacy: true,
                ..Default::default()
            },
            Currency {
                id: 64,
                item: 0xe000_0000_0000_0064,
                name: "Relics of Ossus".into(),
                cap: 1_000,
                weekly_cap: Some(250),
                ..Default::default()
            },
        ])
    }

    fn price(currency: u32, amount: u32) -> Price {
        Price {
            currency,
            amount,
            name: format!("Currency {currency}"),
        }
    }

    fn folder(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("openhero-currencies-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn two_copies_of_the_game_keep_both_earnings() {
        let table = table();
        let (tech, relics) = (table.get(56).unwrap(), table.get(64).unwrap());
        let mut base = Wallet::default();
        base.earn(tech, 100, RESET);
        base.earn(relics, 10, RESET);
        let (mut here, mut there) = (base.clone(), base.clone());
        here.earn(tech, 30, RESET + DAY);
        here.earn(relics, 5, RESET + DAY);
        there.earn(tech, 7, RESET + DAY);
        there.earn(relics, 20, RESET + DAY);
        there.pay(&table, &[price(56, 50)]).unwrap();
        let now = RESET + DAY;
        let both = Wallet {
            legacy: here.legacy.join(&base.legacy, &there.legacy, now),
            character: here.character.join(&base.character, &there.character, now),
        };
        assert_eq!(both.amount(tech), 100 + 30 + 7 - 50);
        assert_eq!(both.amount(relics), 35);
        assert_eq!(both.earned_this_week(relics, now), 35);
        // Nothing changed here, so the other copy's amounts stand.
        assert_eq!(
            base.legacy.join(&base.legacy, &there.legacy, now),
            there.legacy
        );
    }

    #[test]
    fn the_cap_holds_an_earning_back() {
        let table = table();
        let tech = table.get(56).unwrap();
        let mut wallet = Wallet::default();
        assert_eq!(wallet.earn(tech, 10_900, RESET).lost, None);
        let more = wallet.earn(tech, 300, RESET);
        assert_eq!(more.got, 100);
        assert_eq!(more.lost, Some((200, Limit::Held(11_000))));
        assert_eq!(wallet.amount(tech), 11_000);
        assert_eq!(wallet.legacy.0.len(), 1, "the legacy shares it");
        assert!(wallet.character.0.is_empty());
    }

    #[test]
    fn the_weekly_limit_starts_again_on_tuesday_at_noon() {
        let table = table();
        let relics = table.get(64).unwrap();
        let mut wallet = Wallet::default();
        assert_eq!(wallet.earn(relics, 200, RESET).got, 200);
        let more = wallet.earn(relics, 100, RESET + DAY);
        assert_eq!((more.got, more.lost), (50, Some((50, Limit::Weekly(250)))));
        let last = RESET + 7 * DAY - 1;
        assert_eq!(wallet.earn(relics, 1, last).got, 0);
        // Spending does not give the week's limit back.
        wallet.pay(&table, &[price(64, 250)]).unwrap();
        assert_eq!(wallet.earn(relics, 1, last).got, 0);
        assert_eq!(wallet.earned_this_week(relics, last), 250);
        assert_eq!(wallet.earned_this_week(relics, last + 1), 0);
        assert_eq!(wallet.earn(relics, 100, last + 1).got, 100);
        assert_eq!(wallet.earned_this_week(relics, last + 1), 100);
    }

    #[test]
    fn a_clock_moved_back_holds_the_week_for_one_week() {
        let table = table();
        let relics = table.get(64).unwrap();
        let mut wallet = Wallet::default();
        wallet.earn(relics, 250, RESET + 30 * DAY);
        assert!(wallet.set_clock(RESET));
        assert!(!wallet.set_clock(RESET + 1), "it is noted once");
        assert_eq!(wallet.earn(relics, 1, RESET + 1).got, 0);
        // The note is kept when the game is closed meanwhile.
        wallet.character = Amounts::from_text(&wallet.character.to_text()).unwrap();
        assert_eq!(wallet.earn(relics, 1, RESET + 7 * DAY - 1).got, 0);
        assert_eq!(wallet.earn(relics, 1, RESET + 7 * DAY).got, 1);
        assert_eq!(wallet.earned_this_week(relics, RESET + 7 * DAY), 1);
    }

    #[test]
    fn a_price_is_paid_whole_or_not_at_all() {
        let table = table();
        let (tech, relics) = (table.get(56).unwrap(), table.get(64).unwrap());
        let mut wallet = Wallet::default();
        wallet.earn(tech, 100, RESET);
        wallet.earn(relics, 10, RESET);
        let before = wallet.clone();
        let short = wallet
            .pay(&table, &[price(56, 50), price(64, 11)])
            .unwrap_err();
        assert_eq!((short.need, short.have), (11, 10));
        assert!(
            wallet.pay(&table, &[price(56, 60), price(56, 60)]).is_err(),
            "two prices in one currency add up"
        );
        assert!(wallet.pay(&table, &[price(7, 1)]).is_err());
        assert_eq!(wallet, before);
        wallet.pay(&table, &[price(56, 50), price(64, 10)]).unwrap();
        assert_eq!((wallet.amount(tech), wallet.amount(relics)), (50, 0));
        wallet.refund(&table, &[price(56, 50), price(64, 10)]);
        assert_eq!(wallet, before);
    }

    #[test]
    fn amounts_come_back_from_disk_and_an_old_save_has_none() {
        let dir = folder("disk");
        let path = character_file(&dir, "7");
        assert_eq!(Amounts::load(&path).unwrap(), Loaded::default());

        let table = table();
        let relics = table.get(64).unwrap();
        let mut wallet = Wallet::default();
        wallet.earn(relics, 40, RESET);
        wallet.character.save(&path).unwrap();
        let first = wallet.character.clone();
        assert_eq!(Amounts::load(&path).unwrap().amounts, first);

        wallet.earn(relics, 5, RESET);
        wallet.character.save(&path).unwrap();
        // Cut short, the file gives way to the amounts of the write before.
        let text = std::fs::read_to_string(&path).unwrap();
        for cut in [0, 10, text.len() - 6] {
            std::fs::write(&path, &text[..cut]).unwrap();
            let loaded = Amounts::load(&path).unwrap();
            assert!(loaded.recovered);
            assert_eq!(loaded.amounts, first);
        }
        // Without a backup, the lines that are left still count.
        std::fs::remove_file(beside(&path, ".bak")).unwrap();
        std::fs::write(&path, text.replace("end 1\n", "")).unwrap();
        assert_eq!(Amounts::load(&path).unwrap().amounts, wallet.character);
        assert!(beside(&path, ".damaged").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_failed_write_keeps_the_file() {
        let dir = folder("failed");
        let path = character_file(&dir, "7");
        let table = table();
        let relics = table.get(64).unwrap();
        let mut wallet = Wallet::default();
        wallet.earn(relics, 40, RESET);
        wallet.character.save(&path).unwrap();
        let kept = wallet.character.clone();
        // A folder in the backup's place makes the write fail.
        std::fs::create_dir_all(beside(&path, ".bak").join("in the way")).unwrap();
        wallet.earn(relics, 5, RESET);
        assert!(wallet.character.save(&path).is_err());
        assert_eq!(Amounts::load(&path).unwrap().amounts, kept);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_record_gives_caps_wallets_and_places() {
        use fmt_swtor::gom::fields::Field;
        let one = |id, value| Field { id, kind: 0, value };
        let row = |fields| Value::Object(fields);
        let table = Fields {
            header_ids: vec![],
            class: 4,
            fields: vec![one(
                ROWS,
                Value::Map(vec![
                    (
                        Value::Int(1),
                        row(vec![
                            one(ROW_ITEM, Value::Ref(1)),
                            one(ROW_CAP, Value::Int(9)),
                        ]),
                    ),
                    (
                        Value::Int(67),
                        row(vec![
                            one(ROW_ITEM, Value::Ref(5)),
                            one(ROW_ORDER, Value::Int(1)),
                            one(ROW_CAP, Value::Int(1_000)),
                            one(ROW_CATEGORY, Value::Int(4)),
                            one(ROW_WEEKLY_CAP, Value::Int(250)),
                            one(ROW_WALLET, Value::Enum(2)),
                        ]),
                    ),
                    (
                        Value::Int(2),
                        row(vec![
                            one(ROW_ITEM, Value::Ref(6)),
                            one(ROW_CAP, Value::Int(10)),
                        ]),
                    ),
                ]),
            )],
        };
        let categories = Fields {
            header_ids: vec![],
            class: 1,
            fields: vec![one(
                CATEGORY_ROWS,
                Value::Map(vec![(
                    Value::Int(4),
                    row(vec![one(CATEGORY_ORDER, Value::Int(6))]),
                )]),
            )],
        };
        let table = CurrencyTable::read(&table, Some(&categories));
        assert_eq!(table.iter().count(), 2, "credits are kept elsewhere");
        let notes = table.by_item(5).unwrap();
        assert_eq!(
            (notes.id, notes.cap, notes.weekly_cap),
            (67, 1_000, Some(250))
        );
        assert!(notes.legacy);
        assert_eq!(table.category_order(notes), 6);
        let fleet = table.get(2).unwrap();
        assert_eq!((fleet.weekly_cap, fleet.legacy), (None, false));
    }

    /// Reads the player's own install, when there is one.
    #[test]
    fn the_install_names_its_currencies() {
        let Some(root) = tor_vfs::Install::find() else {
            return;
        };
        let install = tor_vfs::Install::open(&root).expect("open SWTOR install");
        let catalog = PrototypeCatalog::with_abilities(&install);
        let table = CurrencyTable::load(&install, &catalog, "en-us").expect("the currency table");
        assert!(table.iter().count() > 90);
        let tech = table.get(56).unwrap();
        assert_eq!(tech.name, "Tech Fragments");
        assert_eq!(tech.record, "itm.loot.token.war_commendation");
        assert_eq!(
            (tech.cap, tech.weekly_cap, tech.legacy),
            (11_000, None, true)
        );
        assert!(!tech.icon.is_empty());
        assert_eq!(table.type_line(tech), "Currency Type: Legacy");
        let relics = table.get(64).unwrap();
        assert_eq!((relics.cap, relics.weekly_cap), (1_000, Some(250)));
        assert_eq!(table.type_line(relics), "Currency Type: Character");
        // The HUD knows a currency by the lower half of its item's id.
        let short: std::collections::HashSet<u32> = table.iter().map(|c| c.item as u32).collect();
        assert_eq!(short.len(), table.iter().count());
    }
}
