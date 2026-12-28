//! `.acb` audio containers (`/resources/<language>/bnk2/*.acb`): one per
//! conversation, holding that conversation's voice lines as whole `.wem`
//! files. Worked out from the 32-bit client's archives:
//!
//! ```text
//! u64 count
//! count x { name (bytes, then a zero byte) | u64 size | u64 offset }
//! the sounds, each a `.wem` (RIFF), packed one after another to the end
//! ```
//!
//! Offsets are from the start of the file. In every file looked at, the
//! first sound begins right after the table and the last ends at the end of
//! the file; the reader checks only that each sound lies inside the file.
//! Each sound comes back as a slice of the input: nothing is copied. The
//! `.wem` itself is read by `wwise::read_wem`.

use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sound<'a> {
    /// The voice line's file name, e.g. `cnv_..._3_m.wem`.
    pub name: &'a str,
    pub bytes: &'a [u8],
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    Short {
        at: usize,
    },
    /// A count no file of this kind could hold.
    Count(u64),
    Name {
        at: usize,
    },
    Outside {
        name: String,
        offset: u64,
        size: u64,
    },
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{self:?}")
    }
}

impl std::error::Error for Error {}

fn u64_at(b: &[u8], at: usize) -> Result<u64, Error> {
    b.get(at..at + 8)
        .map(|x| u64::from_le_bytes(x.try_into().unwrap()))
        .ok_or(Error::Short { at })
}

/// Every sound in an `.acb`, in the order its table lists them.
pub fn read(file: &[u8]) -> Result<Vec<Sound<'_>>, Error> {
    let count = u64_at(file, 0)?;
    // Each table row is at least a one-byte name, its zero and two u64s.
    if count > (file.len() as u64) / 18 {
        return Err(Error::Count(count));
    }
    let mut at = 8;
    let mut out = Vec::with_capacity(count as usize);
    for _ in 0..count {
        let len = file
            .get(at..)
            .and_then(|r| r.iter().position(|b| *b == 0))
            .ok_or(Error::Short { at })?;
        let name = std::str::from_utf8(&file[at..at + len]).map_err(|_| Error::Name { at })?;
        at += len + 1;
        let size = u64_at(file, at)?;
        let offset = u64_at(file, at + 8)?;
        at += 16;
        let end = offset.checked_add(size).filter(|e| *e <= file.len() as u64);
        let Some(end) = end else {
            return Err(Error::Outside {
                name: name.into(),
                offset,
                size,
            });
        };
        out.push(Sound {
            name,
            bytes: &file[offset as usize..end as usize],
        });
    }
    Ok(out)
}

/// Builds an `.acb` from (name, sound) pairs, for tests and tools.
pub fn build(sounds: &[(&str, &[u8])]) -> Vec<u8> {
    let table: usize = 8 + sounds.iter().map(|(n, _)| n.len() + 17).sum::<usize>();
    let mut out = (sounds.len() as u64).to_le_bytes().to_vec();
    let mut offset = table as u64;
    for (name, bytes) in sounds {
        out.extend(name.as_bytes());
        out.push(0);
        out.extend((bytes.len() as u64).to_le_bytes());
        out.extend(offset.to_le_bytes());
        offset += bytes.len() as u64;
    }
    for (_, bytes) in sounds {
        out.extend(*bytes);
    }
    out
}

/// Combat vocal bark category resolved from an `.acb` character voice bundle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CombatBarkKind {
    Aggro,
    LowHealth,
    CriticalHit,
    Defeat,
    Taunt,
    Attack,
    Pain,
    Victory,
}

/// Classifies an `.acb` voice entry name into a combat bark category using
/// SWTOR's voice-bundle naming conventions.
pub fn classify_bark_name(name: &str) -> Option<CombatBarkKind> {
    let lower = name.to_ascii_lowercase();
    if lower.contains("aggro") || lower.contains("engage") || lower.contains("pull") {
        Some(CombatBarkKind::Aggro)
    } else if lower.contains("lowhealth")
        || lower.contains("low_health")
        || lower.contains("wounded")
        || lower.contains("critical_health")
    {
        Some(CombatBarkKind::LowHealth)
    } else if lower.contains("taunt") || lower.contains("challenge") {
        Some(CombatBarkKind::Taunt)
    } else if lower.contains("defeat")
        || lower.contains("death")
        || lower.contains("_die")
        || lower.contains("dying")
    {
        Some(CombatBarkKind::Defeat)
    } else if lower.contains("victory") || lower.contains("kill") || lower.contains("win") {
        Some(CombatBarkKind::Victory)
    } else if lower.contains("pain") || lower.contains("hurt") || lower.contains("hit") {
        Some(CombatBarkKind::Pain)
    } else if lower.contains("crit") {
        Some(CombatBarkKind::CriticalHit)
    } else if lower.contains("attack") || lower.contains("grunt") || lower.contains("effort") {
        Some(CombatBarkKind::Attack)
    } else {
        None
    }
}

/// Indexed view of combat vocal barks inside a borrowed `.acb` file.
#[derive(Debug, Clone, Default)]
pub struct AcbBarkTable<'a> {
    by_kind: std::collections::HashMap<CombatBarkKind, Vec<Sound<'a>>>,
    all: Vec<Sound<'a>>,
}

impl<'a> AcbBarkTable<'a> {
    /// Parses an `.acb` bundle and indexes its entries by [`CombatBarkKind`].
    pub fn parse(file: &'a [u8]) -> Result<Self, Error> {
        let all = read(file)?;
        let mut by_kind: std::collections::HashMap<CombatBarkKind, Vec<Sound<'a>>> =
            std::collections::HashMap::new();
        for s in &all {
            if let Some(kind) = classify_bark_name(s.name) {
                by_kind.entry(kind).or_default().push(s.clone());
            }
        }
        Ok(Self { by_kind, all })
    }

    /// Returns all entries matching `kind`, in archive order.
    pub fn entries_for(&self, kind: CombatBarkKind) -> &[Sound<'a>] {
        self.by_kind.get(&kind).map_or(&[], Vec::as_slice)
    }

    /// Picks a bark for `kind` using `seed`, falling back to `Attack` or
    /// `Pain` for compatible combat categories when an exact bucket is absent.
    pub fn pick(&self, kind: CombatBarkKind, seed: usize) -> Option<&Sound<'a>> {
        let primary = self.entries_for(kind);
        if !primary.is_empty() {
            return Some(&primary[seed % primary.len()]);
        }
        let fallback_kind = match kind {
            CombatBarkKind::CriticalHit | CombatBarkKind::Aggro | CombatBarkKind::Taunt => {
                Some(CombatBarkKind::Attack)
            }
            CombatBarkKind::LowHealth | CombatBarkKind::Defeat => Some(CombatBarkKind::Pain),
            _ => None,
        };
        if let Some(fb) = fallback_kind {
            let entries = self.entries_for(fb);
            if !entries.is_empty() {
                return Some(&entries[seed % entries.len()]);
            }
        }
        None
    }

    /// Total number of raw `.wem` entries in the `.acb`.
    pub fn total_entries(&self) -> usize {
        self.all.len()
    }
}

/// Owned combat bark table decoded from an `.acb` voice bundle for caching in
/// runtime audio resources.
#[derive(Debug, Clone, Default)]
pub struct OwnedAcbBarkTable {
    by_kind: std::collections::HashMap<CombatBarkKind, Vec<(String, Vec<u8>)>>,
}

impl OwnedAcbBarkTable {
    /// Parses an `.acb` byte slice and copies its classified combat bark `.wem`
    /// payloads into an owned lookup table.
    pub fn from_bytes(file: &[u8]) -> Result<Self, Error> {
        let table = AcbBarkTable::parse(file)?;
        let mut by_kind = std::collections::HashMap::new();
        for (kind, sounds) in table.by_kind {
            by_kind.insert(
                kind,
                sounds
                    .into_iter()
                    .map(|s| (s.name.to_string(), s.bytes.to_vec()))
                    .collect(),
            );
        }
        Ok(Self { by_kind })
    }

    /// Returns all owned `(name, wem_bytes)` pairs for `kind`.
    pub fn entries_for(&self, kind: CombatBarkKind) -> &[(String, Vec<u8>)] {
        self.by_kind.get(&kind).map_or(&[], Vec::as_slice)
    }

    /// Picks a bark `(name, wem_bytes)` for `kind` using `seed`.
    pub fn pick(&self, kind: CombatBarkKind, seed: usize) -> Option<(&str, &[u8])> {
        let primary = self.entries_for(kind);
        if !primary.is_empty() {
            let (name, bytes) = &primary[seed % primary.len()];
            return Some((name.as_str(), bytes.as_slice()));
        }
        let fallback_kind = match kind {
            CombatBarkKind::CriticalHit | CombatBarkKind::Aggro | CombatBarkKind::Taunt => {
                Some(CombatBarkKind::Attack)
            }
            CombatBarkKind::LowHealth | CombatBarkKind::Defeat => Some(CombatBarkKind::Pain),
            _ => None,
        };
        if let Some(fb) = fallback_kind {
            let entries = self.entries_for(fb);
            if !entries.is_empty() {
                let (name, bytes) = &entries[seed % entries.len()];
                return Some((name.as_str(), bytes.as_slice()));
            }
        }
        None
    }

    pub fn is_empty(&self) -> bool {
        self.by_kind.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let a = b"RIFF....WAVEfmt one";
        let b = b"RIFF....WAVEfmt two!";
        let file = build(&[("line_1_m.wem", a), ("line_2_f.wem", b)]);
        let s = read(&file).unwrap();
        assert_eq!(s.len(), 2);
        assert_eq!(s[0].name, "line_1_m.wem");
        assert_eq!(s[1].bytes, b);
        // The sounds are slices of the file, not copies.
        assert!(std::ptr::eq(
            s[0].bytes.as_ptr(),
            file[8 + 2 * 29..].as_ptr()
        ));
    }

    #[test]
    fn rejects_damage() {
        let mut file = build(&[("line.wem", b"RIFFdata")]);
        assert!(matches!(read(&file[..20]), Err(Error::Short { .. })));
        // Point the sound past the end.
        let at = 8 + 9 + 8;
        file[at..at + 8].copy_from_slice(&1000u64.to_le_bytes());
        assert!(matches!(read(&file), Err(Error::Outside { .. })));
        assert!(matches!(
            read(&u64::MAX.to_le_bytes()),
            Err(Error::Count(_))
        ));
    }

    #[test]
    fn resolves_live_combat_bark_categories_and_fallbacks() {
        let file = build(&[
            ("voc_sith_aggro_01.wem", b"RIFFaggro1"),
            ("voc_sith_aggro_02.wem", b"RIFFaggro2"),
            ("voc_sith_low_health_01.wem", b"RIFFlowhp"),
            ("voc_sith_crit_01.wem", b"RIFFcrit"),
            ("voc_sith_defeat_01.wem", b"RIFFdefeat"),
            ("voc_sith_taunt_01.wem", b"RIFFtaunt"),
            ("voc_sith_attack_01.wem", b"RIFFatk"),
            ("voc_sith_ambient_chatter.wem", b"RIFFother"),
        ]);
        let table = AcbBarkTable::parse(&file).unwrap();
        assert_eq!(table.total_entries(), 8);
        assert_eq!(table.entries_for(CombatBarkKind::Aggro).len(), 2);
        assert_eq!(
            table.pick(CombatBarkKind::Aggro, 0).unwrap().name,
            "voc_sith_aggro_01.wem"
        );
        assert_eq!(
            table.pick(CombatBarkKind::Aggro, 1).unwrap().name,
            "voc_sith_aggro_02.wem"
        );
        assert_eq!(
            table.pick(CombatBarkKind::LowHealth, 0).unwrap().bytes,
            b"RIFFlowhp"
        );
        assert_eq!(
            table.pick(CombatBarkKind::CriticalHit, 0).unwrap().bytes,
            b"RIFFcrit"
        );
        assert_eq!(
            table.pick(CombatBarkKind::Defeat, 0).unwrap().bytes,
            b"RIFFdefeat"
        );
        assert_eq!(
            table.pick(CombatBarkKind::Taunt, 0).unwrap().bytes,
            b"RIFFtaunt"
        );
        // Owned table mirrors the same resolution.
        let owned = OwnedAcbBarkTable::from_bytes(&file).unwrap();
        assert!(!owned.is_empty());
        assert_eq!(
            owned.pick(CombatBarkKind::Taunt, 3).unwrap().0,
            "voc_sith_taunt_01.wem"
        );
        assert_eq!(
            classify_bark_name("Play_voc_AttackAggro"),
            Some(CombatBarkKind::Aggro)
        );
        assert_eq!(
            classify_bark_name("Play_voc_PainCritical"),
            Some(CombatBarkKind::Pain)
        );
        assert_eq!(
            classify_bark_name("Play_voc_DeathMedium"),
            Some(CombatBarkKind::Defeat)
        );
        assert_eq!(
            classify_bark_name("Play_voc_AttackNormal"),
            Some(CombatBarkKind::Attack)
        );
    }
}
