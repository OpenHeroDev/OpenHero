//! What each letter that a mission script sends says, when it comes and what
//! it carries.
//!
//! A script names a letter by its mail record, such as
//! `mail.location.hoth.class.smuggler.trick_or_treat.allilia_exile`. The
//! letters' senders, titles and texts are in string tables of the install, but
//! nothing there links them to the names. The delivery times, the credits and
//! the items are not in the install either. `data/quests/letters.txt` holds all
//! of this from Jedipedia, with permission. It holds no words of a letter. They
//! are always read from the install.

use std::collections::HashMap;
use std::sync::OnceLock;

use fmt_swtor::stb;
use tor_vfs::Install;

use crate::mail::LetterTexts;
use crate::quest_rewards::CreditTier;

const LINKS_TEXT: &str = include_str!("../../../data/quests/letters.txt");

/// The string ids of one letter, and how it is delivered.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Link {
    sender: u64,
    subject: u64,
    body: u64,
    delivery: Delivery,
}

/// When a letter comes and what it carries.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Delivery {
    /// How long after the script sends it the letter comes.
    pub delay_secs: u64,
    pub credits: Option<CreditTier>,
    /// The ids of the item records, and how many of each.
    pub items: Vec<(u64, u32)>,
}

#[derive(Debug, Default)]
struct Links {
    /// The hash of each string table's file. The tables' paths are not known.
    files: HashMap<u64, u64>,
    letters: HashMap<String, Link>,
}

impl Links {
    /// Reads the links. An error names the line that could not be read.
    fn parse(text: &str) -> Result<Self, String> {
        let mut out = Self::default();
        for (at, line) in text.lines().enumerate() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            out.read_line(line)
                .ok_or_else(|| format!("line {}: {line}", at + 1))?;
        }
        Ok(out)
    }

    fn read_line(&mut self, line: &str) -> Option<()> {
        let mut words = line.split_whitespace();
        match words.next()? {
            "table" => {
                let table = words.next()?.parse().ok()?;
                let file = u64::from_str_radix(words.next()?, 16).ok()?;
                self.files.insert(table, file);
            }
            "letter" => {
                let record = words.next()?.to_ascii_lowercase();
                let link = Link {
                    sender: string_id(words.next()?)?,
                    subject: string_id(words.next()?)?,
                    body: string_id(words.next()?)?,
                    delivery: Delivery {
                        delay_secs: words.next()?.parse::<u64>().ok()?.checked_mul(60)?,
                        credits: match words.next()? {
                            "none" => None,
                            tier => Some(CreditTier::named(tier)?),
                        },
                        items: items(words.next()?)?,
                    },
                };
                if self.letters.insert(record, link).is_some() {
                    return None;
                }
            }
            _ => return None,
        }
        Some(())
    }
}

/// A string's id from `<table>.<number>`.
fn string_id(word: &str) -> Option<u64> {
    let (table, number) = word.split_once('.')?;
    let (table, number): (u32, u32) = (table.parse().ok()?, number.parse().ok()?);
    Some(u64::from(table) << 32 | u64::from(number))
}

/// The items from `<id>*<count>,<id>*<count>`, or `-` for none.
fn items(word: &str) -> Option<Vec<(u64, u32)>> {
    if word == "-" {
        return Some(Vec::new());
    }
    word.split(',')
        .map(|item| {
            let (id, count) = item.split_once('*')?;
            let count = count.parse().ok().filter(|n| *n > 0)?;
            Some((id.parse().ok()?, count))
        })
        .collect()
}

fn links() -> &'static Links {
    static LINKS: OnceLock<Links> = OnceLock::new();
    LINKS.get_or_init(|| {
        Links::parse(LINKS_TEXT).unwrap_or_else(|why| {
            eprintln!("mail: the list of letters could not be read: {why}");
            Links::default()
        })
    })
}

/// The string `id` from the install, or `None` when it is missing or empty.
fn string(install: &Install, links: &Links, id: u64) -> Option<String> {
    let bytes = install.read_hash(*links.files.get(&(id >> 32))?)?.ok()?;
    let entries = stb::read_where(&bytes, |e| e == id).ok()?;
    let text = entries.first()?.text.trim();
    (!text.is_empty()).then(|| text.to_string())
}

/// The sender, the title and the text of the letter `record`. `None` when
/// OpenHero does not know which texts are its own, or the install lacks one.
pub fn texts(install: &Install, record: &str) -> Option<LetterTexts> {
    let links = links();
    let link = links.letters.get(&record.trim().to_ascii_lowercase())?;
    Some(LetterTexts {
        sender: string(install, links, link.sender)?,
        subject: string(install, links, link.subject)?,
        body: string(install, links, link.body)?,
    })
}

/// When the letter `record` comes and what it carries. `None` for a letter
/// that is not in the list.
pub fn delivery(record: &str) -> Option<&'static Delivery> {
    let link = links().letters.get(&record.trim().to_ascii_lowercase())?;
    Some(&link.delivery)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_link_names_a_listed_table() {
        let links = Links::parse(LINKS_TEXT).expect("the shipped list");
        assert!(links.letters.len() > 1_000);
        for (record, link) in &links.letters {
            assert!(record.starts_with("mail."), "{record}");
            for id in [link.sender, link.subject, link.body] {
                assert!(links.files.contains_key(&(id >> 32)), "{record}");
            }
            assert!(link.delivery.items.len() <= crate::mail::MAX_ATTACHMENTS);
        }
    }

    #[test]
    fn a_broken_line_is_named() {
        let error = Links::parse("table 5 ff\nletter mail.a 5.1 5.2\n").unwrap_err();
        assert_eq!(error, "line 2: letter mail.a 5.1 5.2");
        for bad in [
            "letter mail.a 5.1 5.2 5.3",
            "letter mail.a 5.1 5.2 5.3 30 huge -",
            "letter mail.a 5.1 5.2 5.3 30 low 7*0",
            "letter mail.a 5.1 5.2 5.3 30 low 7",
        ] {
            assert!(Links::parse(bad).is_err(), "{bad}");
        }
        let twice = "letter mail.a 5.1 5.2 5.3 0 none -\n".repeat(2);
        assert!(Links::parse(&twice).is_err());
    }

    #[test]
    fn a_letter_has_its_delay_credits_and_items() {
        let text = "letter mail.a 5.1 5.2 5.3 30 medium 7*1,9*6\n\
                    letter mail.b 5.1 5.2 5.3 0 none - own\n";
        let links = Links::parse(text).unwrap();
        assert_eq!(
            links.letters["mail.a"].delivery,
            Delivery {
                delay_secs: 1_800,
                credits: Some(CreditTier::Medium),
                items: vec![(7, 1), (9, 6)],
            }
        );
        assert_eq!(links.letters["mail.b"].delivery, Delivery::default());
        assert!(delivery("mail.not.in.the.list").is_none());
    }

    /// Every item a letter carries is an item record of the installed game,
    /// and every credit tier has a row. Skipped when the game is not installed.
    #[test]
    fn every_enclosure_is_in_the_install() {
        let Some(root) = Install::find() else {
            return;
        };
        let Ok(install) = Install::open(&root) else {
            return;
        };
        let catalog = swtor_world::catalog::PrototypeCatalog::new(&install);
        let carried: Vec<(&String, u64)> = links()
            .letters
            .iter()
            .flat_map(|(record, link)| link.delivery.items.iter().map(move |(id, _)| (record, *id)))
            .collect();
        assert!(carried.len() > 200);
        let names = catalog.names_by_ids(&install, carried.iter().map(|(_, id)| *id));
        for (record, id) in carried {
            let name = names.get(&id).map(String::as_str).unwrap_or_default();
            assert!(name.starts_with("itm."), "{record}: {id} is {name:?}");
        }
        let rewards = crate::quest_rewards::RewardTables::load(&install, &catalog);
        for level in 1..=rewards.max_level() {
            let [low, medium, high] = [CreditTier::Low, CreditTier::Medium, CreditTier::High]
                .map(|tier| rewards.letter_credits(tier, level));
            assert!(
                0 < low && low < medium && medium < high,
                "level {level}: {low} {medium} {high}"
            );
        }
    }

    /// Every linked letter has its words in the installed game. Skipped when
    /// the game is not installed.
    #[test]
    fn every_linked_letter_reads_from_the_install() {
        let Some(root) = Install::find() else {
            return;
        };
        let Ok(install) = Install::open(&root) else {
            return;
        };
        let links = links();
        let mut tables: HashMap<u64, HashMap<u64, bool>> = HashMap::new();
        for (table, file) in &links.files {
            let bytes = install
                .read_hash(*file)
                .unwrap_or_else(|| panic!("table {table} is not in the install"))
                .expect("a readable file");
            let entries = stb::read(&bytes).expect("a string table");
            let filled = entries
                .iter()
                .map(|e| (e.id, !e.text.trim().is_empty()))
                .collect();
            tables.insert(*table, filled);
        }
        for (record, link) in &links.letters {
            for id in [link.sender, link.subject, link.body] {
                assert_eq!(tables[&(id >> 32)].get(&id), Some(&true), "{record}");
            }
        }
        let hoth = "mail.location.hoth.class.smuggler.trick_or_treat.allilia_republic_service";
        let letter = LetterTexts::script(Some(&install), hoth, None);
        assert_eq!(letter.sender, "Alilia");
        assert!(letter.body.contains("Hoth"));
    }
}
