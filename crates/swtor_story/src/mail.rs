//! A character's mailbox, kept in `saves/<char_id>/mail.txt`.
//!
//! Two things put a letter there. A mission script's `Send Mail` command names
//! a mail record, and a script's item that found the bag full waits in a
//! letter. The install holds the letters' words, and [`crate::letter_links`]
//! knows which of them belong to a script's letter name, how long the letter
//! takes and what it carries. A letter on its way is in the file already, with
//! the time it will come.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use fmt_swtor::stb;
use tor_vfs::Install;

use crate::save::{SCHEMA_VERSION, SaveError, atomic_write_str, char_dir};

/// The most attachments the mail window shows on one letter.
pub const MAX_ATTACHMENTS: usize = 8;

/// The string table of the mail window.
const MAIL_TABLE: &str = "gui.mail";
/// Its entries that name the sender of the game's own letters, the title and
/// the text of a letter with lost items, and mail itself.
const TEXT_SYSTEM_SENDER: u32 = 47;
const TEXT_LOST_SUBJECT: u32 = 48;
const TEXT_LOST_BODY: u32 = 49;
const TEXT_MAIL: u32 = 399;

/// Times read before this (2001) come from saves that counted play time
/// instead of the clock.
const FIRST_CLOCK_SECS: u64 = 1_000_000_000;

/// Goes up whenever a mailbox is saved, so the HUD knows to read it again.
static REVISION: AtomicU64 = AtomicU64::new(0);

/// How many times a mailbox has been saved in this run.
pub fn revision() -> u64 {
    REVISION.load(Ordering::Relaxed)
}

/// The clock, in seconds since 1970.
pub fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// One item stack a letter carries. A stack that was taken stays with a count
/// of 0, so the others keep their places in the window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MailAttachment {
    /// The item's record name (`itm.…`).
    pub record: String,
    pub count: u32,
}

/// What a script's letter carries, and how long it takes to come.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Enclosed {
    pub credits: i64,
    pub items: Vec<MailAttachment>,
    pub delay_secs: u64,
}

/// Who a letter is from, its title and its text.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LetterTexts {
    pub sender: String,
    pub subject: String,
    pub body: String,
}

impl LetterTexts {
    /// The texts of the letter `record` that a mission script sends. Where it
    /// is not known which texts are the letter's own, the sender is the one of
    /// the game's own mail, the title is `mission`'s and the text says what is
    /// missing.
    pub fn script(install: Option<&Install>, record: &str, mission: Option<&str>) -> Self {
        if let Some(texts) = install.and_then(|i| crate::letter_links::texts(i, record)) {
            return texts;
        }
        let [sender, mail] = shipped(install, [TEXT_SYSTEM_SENDER, TEXT_MAIL]);
        Self {
            sender: sender.unwrap_or_else(|| "System".into()),
            subject: mission
                .map(str::to_string)
                .or(mail)
                .unwrap_or_else(|| "Letter".into()),
            body: format!(
                "OpenHero does not know which text in the game files belongs to this letter. Its name there is {record}."
            ),
        }
    }

    /// The texts of a letter that holds items the bag had no room for.
    pub fn lost_items(install: Option<&Install>) -> Self {
        let [sender, subject, body] = shipped(
            install,
            [TEXT_SYSTEM_SENDER, TEXT_LOST_SUBJECT, TEXT_LOST_BODY],
        );
        Self {
            sender: sender.unwrap_or_else(|| "System".into()),
            subject: subject.unwrap_or_else(|| "Your items".into()),
            body: body.unwrap_or_else(|| {
                "Your inventory had no room for the items in this letter.".into()
            }),
        }
    }
}

/// The mail window's strings numbered `wanted`, read from the install.
fn shipped<const N: usize>(install: Option<&Install>, wanted: [u32; N]) -> [Option<String>; N] {
    let bytes = install
        .and_then(|i| i.read(&stb::path("en-us", MAIL_TABLE)))
        .and_then(Result::ok);
    let entries = bytes
        .as_deref()
        .and_then(|b| stb::read(b).ok())
        .unwrap_or_default();
    wanted.map(|n| {
        entries
            .iter()
            .find(|e| e.id as u32 == n)
            .map(|e| e.text.to_string())
            .filter(|t| !t.trim().is_empty())
    })
}

/// One letter in a character's mailbox.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MailMessage {
    pub id: u64,
    /// What sent it: a mail record's name, or empty for lost items.
    pub source: String,
    pub sender: String,
    pub subject: String,
    pub body: String,
    /// The credits still in it.
    pub credits: i64,
    pub attachments: Vec<MailAttachment>,
    pub read: bool,
    /// When it came, or when it will come ([`now_secs`]).
    pub received_at_secs: u64,
}

impl MailMessage {
    /// The item stacks still in it.
    pub fn attachment_count(&self) -> usize {
        self.attachments.iter().filter(|a| a.count > 0).count()
    }

    /// Whether it still holds credits or items.
    pub fn holds_anything(&self) -> bool {
        self.credits > 0 || self.attachment_count() > 0
    }

    /// Whether it has come. A letter that was read stays, even if the clock
    /// is set back.
    pub fn has_arrived(&self, now: u64) -> bool {
        self.read || self.received_at_secs <= now
    }

    /// How long ago it came, in seconds. A letter from a save that did not
    /// keep the clock counts as new.
    pub fn age_secs(&self, now: u64) -> u64 {
        if self.received_at_secs < FIRST_CLOCK_SECS {
            0
        } else {
            now.saturating_sub(self.received_at_secs)
        }
    }
}

/// Returns `saves/<char_id>/mail.txt` under `settings_dir`.
pub fn mail_path(settings_dir: &Path, char_id: &str) -> PathBuf {
    char_dir(settings_dir, char_id).join("mail.txt")
}

/// A character's letters.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MailInbox {
    pub schema_version: u32,
    /// Every letter, also those still on their way ([`Self::arrived`]).
    pub messages: Vec<MailMessage>,
    /// The mail records already delivered, with the time through their mission
    /// they last came in ([`Self::deliver_repeat_letter`]). A deleted letter
    /// stays here, so a script that runs again does not send it twice.
    delivered: BTreeMap<String, u64>,
    next_id: u64,
}

impl Default for MailInbox {
    fn default() -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            messages: Vec::new(),
            delivered: BTreeMap::new(),
            next_id: 1,
        }
    }
}

/// What [`MailInbox::take`] handed over.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Taken {
    pub credits: i64,
    pub items: u32,
    /// Items that did not fit and are still in the letter.
    pub left: u32,
}

impl MailInbox {
    fn push(&mut self, source: &str, texts: LetterTexts, enclosed: Enclosed, now: u64) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        self.messages.push(MailMessage {
            id,
            source: source.to_string(),
            sender: texts.sender,
            subject: texts.subject,
            body: texts.body,
            credits: enclosed.credits.max(0),
            attachments: enclosed.items,
            read: false,
            received_at_secs: now.saturating_add(enclosed.delay_secs),
        });
        id
    }

    /// Whether the letter `record` has come before.
    pub fn was_delivered(&self, record: &str) -> bool {
        self.was_delivered_in(record, 0)
    }

    /// Whether the letter `record` has come in time `repeat` through its
    /// mission, or in a later one.
    pub fn was_delivered_in(&self, record: &str, repeat: u64) -> bool {
        self.delivered
            .get(&record.trim().to_ascii_lowercase())
            .is_some_and(|last| *last >= repeat)
    }

    /// Delivers the letter `record` that a script sends, the first time only,
    /// at once and with nothing in it.
    pub fn deliver_script_letter(
        &mut self,
        record: &str,
        texts: LetterTexts,
        now: u64,
    ) -> Option<u64> {
        self.deliver_repeat_letter(record, 0, texts, Enclosed::default(), now)
    }

    /// Delivers the letter `record` that a script of a mission sends, once
    /// for each time through that mission. `repeat` counts them from 0
    /// ([`crate::quests::Missions::repeat_number`]). The letter shows once its
    /// delay is over, also when the game was closed in between.
    pub fn deliver_repeat_letter(
        &mut self,
        record: &str,
        repeat: u64,
        texts: LetterTexts,
        enclosed: Enclosed,
        now: u64,
    ) -> Option<u64> {
        let record = record.trim();
        if record.is_empty() || self.was_delivered_in(record, repeat) {
            return None;
        }
        self.delivered.insert(record.to_ascii_lowercase(), repeat);
        Some(self.push(record, texts, enclosed, now))
    }

    /// Holds items the bag had no room for, in as many letters as they need.
    pub fn hold_items(&mut self, items: Vec<MailAttachment>, texts: &LetterTexts, now: u64) {
        let items: Vec<_> = items.into_iter().filter(|a| a.count > 0).collect();
        for part in items.chunks(MAX_ATTACHMENTS) {
            let enclosed = Enclosed {
                items: part.to_vec(),
                ..Default::default()
            };
            self.push("", texts.clone(), enclosed, now);
        }
    }

    /// The letters that have come by `now`, the oldest first.
    pub fn arrived(&self, now: u64) -> Vec<&MailMessage> {
        let mut out: Vec<_> = self
            .messages
            .iter()
            .filter(|m| m.has_arrived(now))
            .collect();
        out.sort_by_key(|m| m.received_at_secs);
        out
    }

    /// When the next letter on its way comes.
    pub fn next_arrival(&self, now: u64) -> Option<u64> {
        self.messages
            .iter()
            .filter(|m| !m.has_arrived(now))
            .map(|m| m.received_at_secs)
            .min()
    }

    /// How many of the letters that have come are unread.
    pub fn unread_count(&self, now: u64) -> usize {
        self.messages
            .iter()
            .filter(|m| !m.read && m.has_arrived(now))
            .count()
    }

    pub fn has_unread(&self, now: u64) -> bool {
        self.unread_count(now) > 0
    }

    pub fn get(&self, id: u64) -> Option<&MailMessage> {
        self.messages.iter().find(|m| m.id == id)
    }

    pub fn mark_read(&mut self, id: u64) -> bool {
        match self.messages.iter_mut().find(|m| m.id == id) {
            Some(msg) => {
                msg.read = true;
                true
            }
            None => false,
        }
    }

    /// Takes the credits and items out of letter `id`, or with `slot` only
    /// the item in that place (from 0). `put` is given a record and a count
    /// and returns how many of them found room. The rest stay in the letter.
    /// A letter something was taken from counts as read.
    pub fn take(
        &mut self,
        id: u64,
        slot: Option<usize>,
        put: &mut dyn FnMut(&str, u32) -> u32,
    ) -> Taken {
        let mut taken = Taken::default();
        let Some(msg) = self.messages.iter_mut().find(|m| m.id == id) else {
            return taken;
        };
        if slot.is_none() {
            taken.credits = std::mem::take(&mut msg.credits).max(0);
        }
        for (at, item) in msg.attachments.iter_mut().enumerate() {
            if item.count == 0 || slot.is_some_and(|s| s != at) {
                continue;
            }
            let fitted = put(&item.record, item.count).min(item.count);
            item.count -= fitted;
            taken.items += fitted;
            taken.left += item.count;
        }
        msg.read |= taken.credits > 0 || taken.items > 0;
        taken
    }

    pub fn delete_message(&mut self, id: u64) -> bool {
        let before = self.messages.len();
        self.messages.retain(|m| m.id != id);
        self.messages.len() < before
    }

    /// The mailbox as `mail.txt` holds it: a `delivered <record>` line for
    /// each script letter that has come, and a `mail` line of 12 columns for
    /// each letter. The time through its mission follows the record, unless it
    /// is 0. Column 3 and the two claimed marks are kept from the
    /// first version of the file.
    pub fn to_text(&self) -> String {
        let mut out = format!("schema_version = {}\n", self.schema_version);
        for (record, repeat) in &self.delivered {
            match repeat {
                0 => out.push_str(&format!("delivered {record}\n")),
                n => out.push_str(&format!("delivered {record} {n}\n")),
            }
        }
        for msg in &self.messages {
            let items = if msg.attachments.is_empty() {
                "none".to_string()
            } else {
                let each: Vec<String> = msg
                    .attachments
                    .iter()
                    .map(|a| format!("{}*{}", a.record, a.count))
                    .collect();
                each.join(";")
            };
            out.push_str(&format!(
                "mail {} | {} | 0 | {} | {} | {} | {} | {} | {} | {} | {} | {}\n",
                msg.id,
                escape_pipe(&msg.source),
                escape_pipe(&msg.sender),
                escape_pipe(&msg.subject),
                escape_pipe(&msg.body),
                msg.credits,
                items,
                u8::from(msg.read),
                u8::from(msg.credits <= 0),
                u8::from(msg.attachment_count() == 0),
                msg.received_at_secs
            ));
        }
        out
    }

    /// Reads `mail.txt`.
    pub fn from_text(text: &str) -> Result<Self, SaveError> {
        let mut inbox = Self::default();
        let mut seen_version = false;

        for raw in text.lines() {
            let line = raw.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if let Some(rest) = line.strip_prefix("schema_version") {
                let trimmed = rest.trim().trim_start_matches('=').trim();
                let v = trimmed.parse::<u32>().map_err(|_| {
                    SaveError::Malformed(format!("invalid schema_version '{trimmed}'"))
                })?;
                if v == 0 || v > SCHEMA_VERSION {
                    return Err(SaveError::UnsupportedSchemaVersion(v));
                }
                inbox.schema_version = v;
                seen_version = true;
            } else if let Some(rest) = line.strip_prefix("delivered ") {
                let rest = rest.trim();
                let (record, repeat) = rest
                    .rsplit_once(' ')
                    .and_then(|(record, n)| Some((record.trim_end(), n.parse().ok()?)))
                    .unwrap_or((rest, 0));
                inbox.delivered.insert(record.to_ascii_lowercase(), repeat);
            } else if let Some(rest) = line.strip_prefix("mail ") {
                let parts: Vec<&str> = rest.split('|').map(str::trim).collect();
                if parts.len() != 12 {
                    return Err(SaveError::Malformed(format!("invalid mail line '{line}'")));
                }
                let id = parts[0]
                    .parse::<u64>()
                    .map_err(|_| SaveError::Malformed(format!("invalid mail id '{}'", parts[0])))?;
                let credits = parts[6]
                    .parse::<i64>()
                    .map_err(|_| SaveError::Malformed(format!("invalid credits '{}'", parts[6])))?;
                inbox.next_id = inbox.next_id.max(id.saturating_add(1));
                inbox.messages.push(MailMessage {
                    id,
                    source: unescape_pipe(parts[1]),
                    sender: unescape_pipe(parts[3]),
                    subject: unescape_pipe(parts[4]),
                    body: unescape_pipe(parts[5]),
                    credits: if parts[9] == "0" { credits } else { 0 },
                    attachments: attachments_of(parts[7], parts[10] != "0"),
                    read: parts[8] != "0",
                    received_at_secs: parts[11].parse::<u64>().unwrap_or(0),
                });
            }
        }

        if !seen_version && !text.trim().is_empty() {
            return Err(SaveError::Malformed(
                "missing schema_version in mail.txt".to_string(),
            ));
        }

        Ok(inbox)
    }

    /// Atomically saves `saves/<char_id>/mail.txt` via [`crate::save::atomic_write_str`].
    pub fn save(&self, settings_dir: &Path, char_id: &str) -> std::io::Result<()> {
        let path = mail_path(settings_dir, char_id);
        atomic_write_str(&path, &self.to_text())?;
        REVISION.fetch_add(1, Ordering::Relaxed);
        Ok(())
    }

    /// Loads `saves/<char_id>/mail.txt`, returning an empty inbox if missing.
    pub fn load(settings_dir: &Path, char_id: &str) -> Result<Self, SaveError> {
        let path = mail_path(settings_dir, char_id);
        match std::fs::read_to_string(&path) {
            Ok(text) => Self::from_text(&text),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(err) => Err(SaveError::Malformed(err.to_string())),
        }
    }
}

/// Loads a character's mailbox, changes it with `change` and saves it. A file
/// that cannot be read is left as it is.
pub fn edit<T>(
    settings_dir: &Path,
    char_id: &str,
    change: impl FnOnce(&mut MailInbox) -> T,
) -> Result<T, SaveError> {
    let mut inbox = MailInbox::load(settings_dir, char_id)?;
    let before = inbox.clone();
    let out = change(&mut inbox);
    if inbox != before {
        inbox
            .save(settings_dir, char_id)
            .map_err(|e| SaveError::Malformed(e.to_string()))?;
    }
    Ok(out)
}

/// The item column: `<record>*<count>` joined by `;`, or `none`. A record
/// without a count is from the first version of the file, which held one item.
fn attachments_of(column: &str, claimed: bool) -> Vec<MailAttachment> {
    if column.is_empty() || column.eq_ignore_ascii_case("none") {
        return Vec::new();
    }
    column
        .split(';')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|item| {
            let (record, count) = match item.rsplit_once('*') {
                Some((record, n)) => (record, n.parse().unwrap_or(1)),
                None => (item, 1),
            };
            MailAttachment {
                record: record.to_string(),
                count: if claimed { 0 } else { count },
            }
        })
        .collect()
}

fn escape_pipe(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('|', "\\p")
        .replace('\n', "\\n")
}

fn unescape_pipe(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            match chars.next() {
                Some('p') => out.push('|'),
                Some('n') => out.push('\n'),
                Some('\\') => out.push('\\'),
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
                None => out.push('\\'),
            }
        } else {
            out.push(ch);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    static TEST_SEQ: AtomicU64 = AtomicU64::new(0);

    fn temp_dir(prefix: &str) -> PathBuf {
        let seq = TEST_SEQ.fetch_add(1, Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("openhero_{prefix}_{}_{}", std::process::id(), seq));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn stack(record: &str, count: u32) -> MailAttachment {
        MailAttachment {
            record: record.into(),
            count,
        }
    }

    #[test]
    fn a_script_letter_comes_once_even_after_a_restart_and_a_delete() {
        let dir = temp_dir("mail_once");
        let name = "mail.location.tython.forge.completed";
        let send = || {
            edit(&dir, "hero_1", |inbox| {
                let texts = LetterTexts::script(None, name, Some("The Forge"));
                inbox.deliver_script_letter(name, texts, 2_000_000_000)
            })
            .unwrap()
        };
        let id = send().expect("the first time it comes");
        assert_eq!(send(), None);

        let inbox = MailInbox::load(&dir, "hero_1").unwrap();
        assert_eq!(inbox.messages.len(), 1);
        assert_eq!(inbox.messages[0].subject, "The Forge");
        assert!(inbox.messages[0].body.contains(name));
        assert!(!inbox.messages[0].holds_anything());

        edit(&dir, "hero_1", |inbox| inbox.delete_message(id)).unwrap();
        assert_eq!(send(), None);
        let inbox = MailInbox::load(&dir, "hero_1").unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        assert!(inbox.messages.is_empty());
        assert!(inbox.was_delivered(name));
    }

    #[test]
    fn a_letter_of_a_repeatable_mission_comes_once_each_time_through() {
        let name = "mail.daily.done";
        // A file from before the times through were kept.
        let old = format!("schema_version = 1\ndelivered {name}\n");
        let mut inbox = MailInbox::from_text(&old).unwrap();
        let send = |inbox: &mut MailInbox, repeat| {
            inbox
                .deliver_repeat_letter(name, repeat, Default::default(), Default::default(), 0)
                .is_some()
        };
        assert!(!send(&mut inbox, 0));
        assert!(send(&mut inbox, 1));
        assert!(!send(&mut inbox, 1));
        let mut back = MailInbox::from_text(&inbox.to_text()).unwrap();
        assert_eq!(back, inbox);
        assert!(!send(&mut back, 1));
        assert!(send(&mut back, 2));
        assert_eq!(back.messages.len(), 2);
        assert!(back.was_delivered(name));
    }

    #[test]
    fn taking_something_out_of_a_letter_marks_it_read() {
        let mut inbox = MailInbox::default();
        inbox.hold_items(vec![stack("itm.a", 1)], &LetterTexts::lost_items(None), 0);
        let id = inbox.messages[0].id;
        inbox.take(id, None, &mut |_, _| 0);
        assert!(inbox.has_unread(0), "nothing was taken");
        inbox.take(id, Some(0), &mut |_, n| n);
        assert!(!inbox.has_unread(0));
    }

    #[test]
    fn a_letter_keeps_what_does_not_fit_and_its_places() {
        let mut inbox = MailInbox::default();
        let texts = LetterTexts::lost_items(None);
        inbox.hold_items(
            vec![stack("itm.a", 2), stack("itm.b", 5), stack("itm.none", 0)],
            &texts,
            2_000_000_000,
        );
        let id = inbox.messages[0].id;
        assert_eq!(inbox.get(id).unwrap().attachment_count(), 2);

        // The bag has room for three.
        let mut room = 3;
        let taken = inbox.take(id, None, &mut |_, count| {
            let fits = count.min(room);
            room -= fits;
            fits
        });
        assert_eq!((taken.items, taken.left), (3, 4));
        assert_eq!(
            inbox.get(id).unwrap().attachments,
            [stack("itm.a", 0), stack("itm.b", 4)]
        );

        // What is left survives a save, in the same place.
        let mut back = MailInbox::from_text(&inbox.to_text()).unwrap();
        assert_eq!(back, inbox);
        assert_eq!(back.take(id, Some(0), &mut |_, n| n), Taken::default());
        assert_eq!(back.take(id, Some(1), &mut |_, n| n).items, 4);
        assert!(!back.get(id).unwrap().holds_anything());
        assert_eq!(back.take(id, None, &mut |_, n| n), Taken::default());
    }

    #[test]
    fn a_letter_on_its_way_shows_when_its_time_comes() {
        let now = 2_000_000_000;
        let mut inbox = MailInbox::default();
        let slow = Enclosed {
            credits: 250,
            items: vec![stack("itm.gift", 2)],
            delay_secs: 1_800,
        };
        let id = inbox
            .deliver_repeat_letter("mail.slow", 0, LetterTexts::default(), slow, now)
            .unwrap();
        inbox.deliver_script_letter("mail.fast", LetterTexts::default(), now + 60);
        // The delay outlives a restart.
        let mut inbox = MailInbox::from_text(&inbox.to_text()).unwrap();
        let shown = |inbox: &MailInbox, at| -> Vec<String> {
            let letters = inbox.arrived(at);
            letters.iter().map(|m| m.source.clone()).collect()
        };
        assert_eq!(shown(&inbox, now + 1_799), ["mail.fast"]);
        assert_eq!(inbox.unread_count(now + 1_799), 1);
        assert_eq!(inbox.next_arrival(now + 1_799), Some(now + 1_800));
        assert_eq!(shown(&inbox, now + 1_800), ["mail.fast", "mail.slow"]);
        assert_eq!(inbox.unread_count(now + 1_800), 2);
        assert_eq!(inbox.next_arrival(now + 1_800), None);

        let taken = inbox.take(id, None, &mut |_, n| n);
        assert_eq!((taken.credits, taken.items, taken.left), (250, 2, 0));
        // The clock was set back after the letter was read.
        assert_eq!(shown(&inbox, now), ["mail.slow"]);
    }

    #[test]
    fn many_lost_items_share_letters_of_eight() {
        let mut inbox = MailInbox::default();
        let items = (0..10).map(|i| stack(&format!("itm.{i}"), 1)).collect();
        inbox.hold_items(items, &LetterTexts::lost_items(None), 0);
        let counts: Vec<_> = inbox
            .messages
            .iter()
            .map(|m| m.attachment_count())
            .collect();
        assert_eq!(counts, [8, 2]);
    }

    #[test]
    fn the_first_version_of_the_file_still_reads() {
        let text = "schema_version = 1\n\
             mail 4 | qst.a | 1 | Someone | Title | One\\pTwo | 500 | itm.gift | 1 | 0 | 0 | 50\n\
             mail 5 | qst.b | 1 | Someone | Title | Text | 500 | itm.gift | 0 | 1 | 1 | 50\n";
        let mut inbox = MailInbox::from_text(text).unwrap();
        assert_eq!(inbox.messages[0].body, "One|Two");
        assert_eq!(inbox.messages[0].attachments, [stack("itm.gift", 1)]);
        assert_eq!(inbox.messages[0].age_secs(2_000_000_000), 0);
        assert!(!inbox.messages[1].holds_anything());
        assert_eq!(inbox.unread_count(100), 1);
        assert_eq!(inbox.take(4, None, &mut |_, n| n).credits, 500);
        assert_eq!(inbox.take(4, None, &mut |_, n| n).credits, 0);
        // A new letter does not reuse a number.
        inbox.hold_items(vec![stack("itm.c", 1)], &LetterTexts::lost_items(None), 0);
        assert_eq!(inbox.messages[2].id, 6);
    }

    #[test]
    fn a_mailbox_that_cannot_be_read_is_left_alone() {
        let dir = temp_dir("mail_broken");
        let path = mail_path(&dir, "hero_1");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "schema_version = 1\nmail nonsense\n").unwrap();
        let sent = edit(&dir, "hero_1", |inbox| {
            inbox.deliver_script_letter("mail.a", LetterTexts::default(), 0)
        });
        let kept = std::fs::read_to_string(&path).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        assert!(sent.is_err());
        assert!(kept.contains("nonsense"));
    }
}
