//! Story follow-up mail triggers, `.stb` string resolution, and per-character
//! `mail.txt` inbox persistence.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use fmt_swtor::stb;
use tor_vfs::Install;

use crate::save::{SCHEMA_VERSION, SaveError, atomic_write_str, char_dir};

/// One story mail trigger loaded from `data/quests/mail_triggers.txt`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MailTrigger {
    pub mission_id: String,
    /// `None` matches any completed step (`*`).
    pub completed_step: Option<u32>,
    pub sender: String,
    pub subject_stb: String,
    pub body_stb: String,
    pub credits: i64,
    pub optional_item: Option<String>,
}

/// Table of story mail triggers keyed by `(mission_id, completed_step)`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MailTriggerTable {
    pub triggers: Vec<MailTrigger>,
}

impl MailTriggerTable {
    /// Loads triggers from `path`, returning an empty table if missing.
    pub fn load(path: &Path) -> Self {
        match std::fs::read_to_string(path) {
            Ok(text) => Self::from_text(&text),
            Err(_) => Self::default(),
        }
    }

    /// Parses `data/quests/mail_triggers.txt` lines.
    pub fn from_text(text: &str) -> Self {
        let mut triggers = Vec::new();
        for raw in text.lines() {
            let line = raw.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let parts: Vec<&str> = line.split('|').map(str::trim).collect();
            if parts.len() < 7 {
                continue;
            }
            let mission_id = parts[0].to_string();
            let completed_step = if parts[1] == "*" {
                None
            } else {
                match parts[1].parse::<u32>() {
                    Ok(step) => Some(step),
                    Err(_) => continue,
                }
            };
            let sender = parts[2].to_string();
            let subject_stb = parts[3].to_string();
            let body_stb = parts[4].to_string();
            let credits = parts[5].parse::<i64>().unwrap_or(0);
            let optional_item = if parts[6].is_empty() || parts[6].eq_ignore_ascii_case("none") {
                None
            } else {
                Some(parts[6].to_string())
            };
            triggers.push(MailTrigger {
                mission_id,
                completed_step,
                sender,
                subject_stb,
                body_stb,
                credits,
                optional_item,
            });
        }
        Self { triggers }
    }

    /// Returns all triggers matching `(mission_id, completed_step)`.
    pub fn matching(&self, mission_id: &str, completed_step: u32) -> Vec<&MailTrigger> {
        self.triggers
            .iter()
            .filter(|t| {
                t.mission_id.eq_ignore_ascii_case(mission_id)
                    && t.completed_step.is_none_or(|s| s == completed_step)
            })
            .collect()
    }
}

/// Parses a `table:id` or `table#id` `.stb` reference.
pub fn parse_stb_ref(spec: &str) -> Option<(&str, u64)> {
    let trimmed = spec.trim();
    let (table, raw_id) = trimmed
        .rsplit_once(':')
        .or_else(|| trimmed.rsplit_once('#'))?;
    let table = table.trim();
    let id = raw_id.trim().parse::<u64>().ok()?;
    if table.is_empty() {
        return None;
    }
    Some((table, id))
}

/// Resolves a `.stb` string reference using `lookup(table, id)`, falling back
/// to the literal `spec` text when `spec` is not a table reference or is absent.
pub fn resolve_stb_text(spec: &str, lookup: &mut dyn FnMut(&str, u64) -> Option<String>) -> String {
    if let Some((table, id)) = parse_stb_ref(spec)
        && let Some(resolved) = lookup(table, id)
    {
        return resolved;
    }
    spec.to_string()
}

/// Resolves a `.stb` reference against a mounted SWTOR [`Install`], caching
/// raw table bytes in `cache`.
pub fn resolve_stb_from_install(
    spec: &str,
    install: &Install,
    cache: &mut HashMap<String, Vec<u8>>,
) -> String {
    resolve_stb_text(spec, &mut |table, id| {
        if !cache.contains_key(table) {
            if let Some(Ok(bytes)) = install.read(&stb::path("en-us", table)) {
                cache.insert(table.to_string(), bytes.into_owned());
            } else {
                return None;
            }
        }
        let bytes = cache.get(table)?;
        let entries = stb::read(bytes).ok()?;
        stb::exact(&entries, id)
            .into_iter()
            .next()
            .map(|e| e.text.to_string())
    })
}

/// One story mail message in a character's inbox (`saves/<char_id>/mail.txt`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MailMessage {
    pub id: u64,
    pub mission_id: String,
    pub completed_step: u32,
    pub sender: String,
    pub subject: String,
    pub body: String,
    pub credits: i64,
    pub item_fqn: Option<String>,
    pub read: bool,
    pub credits_claimed: bool,
    pub item_claimed: bool,
    pub received_at_secs: u64,
}

impl MailMessage {
    /// Number of unclaimed attachments (`credits > 0` and/or `item_fqn`).
    pub fn unclaimed_attachment_count(&self) -> usize {
        let mut count = 0;
        if self.credits > 0 && !self.credits_claimed {
            count += 1;
        }
        if self.item_fqn.is_some() && !self.item_claimed {
            count += 1;
        }
        count
    }

    /// Unclaimed credits remaining on this message.
    pub fn unclaimed_credits(&self) -> i64 {
        if self.credits > 0 && !self.credits_claimed {
            self.credits
        } else {
            0
        }
    }
}

/// Returns `saves/<char_id>/mail.txt` under `settings_dir`.
pub fn mail_path(settings_dir: &Path, char_id: &str) -> PathBuf {
    char_dir(settings_dir, char_id).join("mail.txt")
}

/// Per-character story mail inbox persisted in `saves/<char_id>/mail.txt`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MailInbox {
    pub schema_version: u32,
    pub messages: Vec<MailMessage>,
    next_id: u64,
}

impl Default for MailInbox {
    fn default() -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            messages: Vec::new(),
            next_id: 1,
        }
    }
}

impl MailInbox {
    /// Delivers any matching triggers for `(mission_id, completed_step)` that
    /// have not already been delivered to this inbox.
    pub fn deliver_for_step(
        &mut self,
        triggers: &MailTriggerTable,
        mission_id: &str,
        completed_step: u32,
        now_secs: u64,
        stb_lookup: &mut dyn FnMut(&str, u64) -> Option<String>,
    ) -> Vec<u64> {
        let mut delivered = Vec::new();
        for trig in triggers.matching(mission_id, completed_step) {
            let already_delivered = self.messages.iter().any(|m| {
                m.mission_id.eq_ignore_ascii_case(&trig.mission_id)
                    && m.completed_step == completed_step
                    && m.sender == trig.sender
            });
            if already_delivered {
                continue;
            }
            let id = self.next_id;
            self.next_id += 1;
            let subject = resolve_stb_text(&trig.subject_stb, stb_lookup);
            let body = resolve_stb_text(&trig.body_stb, stb_lookup);
            self.messages.push(MailMessage {
                id,
                mission_id: trig.mission_id.clone(),
                completed_step,
                sender: trig.sender.clone(),
                subject,
                body,
                credits: trig.credits,
                item_fqn: trig.optional_item.clone(),
                read: false,
                credits_claimed: trig.credits <= 0,
                item_claimed: trig.optional_item.is_none(),
                received_at_secs: now_secs,
            });
            delivered.push(id);
        }
        delivered
    }

    pub fn unread_count(&self) -> usize {
        self.messages.iter().filter(|m| !m.read).count()
    }

    pub fn has_unread(&self) -> bool {
        self.unread_count() > 0
    }

    pub fn get(&self, id: u64) -> Option<&MailMessage> {
        self.messages.iter().find(|m| m.id == id)
    }

    pub fn mark_read(&mut self, id: u64) -> bool {
        if let Some(msg) = self.messages.iter_mut().find(|m| m.id == id) {
            msg.read = true;
            true
        } else {
            false
        }
    }

    /// Claims attached credits once and returns the amount granted.
    pub fn claim_credits(&mut self, id: u64) -> i64 {
        let Some(msg) = self.messages.iter_mut().find(|m| m.id == id) else {
            return 0;
        };
        if msg.credits_claimed || msg.credits <= 0 {
            return 0;
        }
        msg.credits_claimed = true;
        msg.credits
    }

    /// Claims the attached item FQN once and returns it.
    pub fn claim_item(&mut self, id: u64) -> Option<String> {
        let msg = self.messages.iter_mut().find(|m| m.id == id)?;
        if msg.item_claimed {
            return None;
        }
        let item = msg.item_fqn.clone()?;
        msg.item_claimed = true;
        Some(item)
    }

    /// Claims both credits and any attached item on message `id`.
    pub fn claim_all(&mut self, id: u64) -> (i64, Option<String>) {
        let credits = self.claim_credits(id);
        let item = self.claim_item(id);
        (credits, item)
    }

    pub fn delete_message(&mut self, id: u64) -> bool {
        let before = self.messages.len();
        self.messages.retain(|m| m.id != id);
        self.messages.len() < before
    }

    /// Serializes inbox state into `mail.txt` format.
    pub fn to_text(&self) -> String {
        let mut out = format!("schema_version = {}\n", self.schema_version);
        for msg in &self.messages {
            let item = msg.item_fqn.as_deref().unwrap_or("none");
            let subj = escape_pipe(&msg.subject);
            let body = escape_pipe(&msg.body);
            out.push_str(&format!(
                "mail {} | {} | {} | {} | {} | {} | {} | {} | {} | {} | {} | {}\n",
                msg.id,
                msg.mission_id,
                msg.completed_step,
                escape_pipe(&msg.sender),
                subj,
                body,
                msg.credits,
                item,
                u8::from(msg.read),
                u8::from(msg.credits_claimed),
                u8::from(msg.item_claimed),
                msg.received_at_secs
            ));
        }
        out
    }

    /// Parses `mail.txt` text into a [`MailInbox`].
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
            } else if let Some(rest) = line.strip_prefix("mail ") {
                let parts: Vec<&str> = rest.split('|').map(str::trim).collect();
                if parts.len() != 12 {
                    return Err(SaveError::Malformed(format!("invalid mail line '{line}'")));
                }
                let id = parts[0]
                    .parse::<u64>()
                    .map_err(|_| SaveError::Malformed(format!("invalid mail id '{}'", parts[0])))?;
                let mission_id = parts[1].to_string();
                let completed_step = parts[2]
                    .parse::<u32>()
                    .map_err(|_| SaveError::Malformed(format!("invalid step '{}'", parts[2])))?;
                let sender = unescape_pipe(parts[3]);
                let subject = unescape_pipe(parts[4]);
                let body = unescape_pipe(parts[5]);
                let credits = parts[6]
                    .parse::<i64>()
                    .map_err(|_| SaveError::Malformed(format!("invalid credits '{}'", parts[6])))?;
                let item_fqn = if parts[7].is_empty() || parts[7].eq_ignore_ascii_case("none") {
                    None
                } else {
                    Some(parts[7].to_string())
                };
                let read = parts[8] != "0";
                let credits_claimed = parts[9] != "0";
                let item_claimed = parts[10] != "0";
                let received_at_secs = parts[11].parse::<u64>().unwrap_or(0);
                inbox.next_id = inbox.next_id.max(id.saturating_add(1));
                inbox.messages.push(MailMessage {
                    id,
                    mission_id,
                    completed_step,
                    sender,
                    subject,
                    body,
                    credits,
                    item_fqn,
                    read,
                    credits_claimed,
                    item_claimed,
                    received_at_secs,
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
        atomic_write_str(&path, &self.to_text())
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
    use std::sync::atomic::{AtomicU64, Ordering};

    static TEST_SEQ: AtomicU64 = AtomicU64::new(0);

    fn temp_dir(prefix: &str) -> PathBuf {
        let seq = TEST_SEQ.fetch_add(1, Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("openhero_{prefix}_{}_{}", std::process::id(), seq));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn mail_triggers_match_and_resolve_stb_strings() {
        let triggers = MailTriggerTable::from_text(
            "qst.tython.forge | 3 | Master Orgus | str.gui.mail:1001 | str.gui.mail:1002 | 500 | itm.gen.gift_01\n\
             qst.korriban.trials | * | Overseer Tremel | Fallback Subject | Fallback Body | 250 | none\n",
        );

        assert_eq!(triggers.matching("qst.tython.forge", 2).len(), 0);
        assert_eq!(triggers.matching("qst.tython.forge", 3).len(), 1);
        assert_eq!(triggers.matching("qst.korriban.trials", 99).len(), 1);

        let mut inbox = MailInbox::default();
        let delivered = inbox.deliver_for_step(
            &triggers,
            "qst.tython.forge",
            3,
            1200,
            &mut |table, id| match (table, id) {
                ("str.gui.mail", 1001) => Some("Well Done, Padawan".to_string()),
                ("str.gui.mail", 1002) => Some("Please accept this gift.".to_string()),
                _ => None,
            },
        );
        assert_eq!(delivered.len(), 1);
        assert_eq!(inbox.unread_count(), 1);
        assert_eq!(inbox.messages[0].subject, "Well Done, Padawan");
        assert_eq!(inbox.messages[0].body, "Please accept this gift.");

        // Duplicate delivery for the same step is ignored.
        let dup = inbox.deliver_for_step(&triggers, "qst.tython.forge", 3, 1300, &mut |_, _| None);
        assert!(dup.is_empty());
    }

    #[test]
    fn mail_txt_round_trip_and_attachment_claims() {
        let dir = temp_dir("mail_save");
        let triggers = MailTriggerTable::from_text(
            "qst.tython.forge | * | Master Orgus | Subject | Body | 500 | itm.gen.gift_01\n",
        );
        let mut inbox = MailInbox::default();
        let ids = inbox.deliver_for_step(&triggers, "qst.tython.forge", 1, 50, &mut |_, _| None);
        let id = ids[0];

        assert!(inbox.mark_read(id));
        assert_eq!(inbox.unread_count(), 0);
        assert_eq!(inbox.claim_credits(id), 500);
        assert_eq!(inbox.claim_credits(id), 0);
        assert_eq!(inbox.claim_item(id).as_deref(), Some("itm.gen.gift_01"));
        assert_eq!(inbox.claim_item(id), None);

        inbox.save(&dir, "hero_1").unwrap();
        let loaded = MailInbox::load(&dir, "hero_1").unwrap();
        let _ = std::fs::remove_dir_all(&dir);

        assert_eq!(loaded, inbox);
        assert!(loaded.messages[0].read);
        assert!(loaded.messages[0].credits_claimed);
        assert!(loaded.messages[0].item_claimed);
    }

    #[test]
    fn mail_triggers_txt_parses_repository_file() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .join("data/quests/mail_triggers.txt");
        let table = MailTriggerTable::load(&path);
        assert!(!table.triggers.is_empty());
    }
}
