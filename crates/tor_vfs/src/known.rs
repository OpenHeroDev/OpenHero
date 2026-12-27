//! Known files: a small sample of the install, recorded once and compared
//! after every patch, so a game update that changes a file format is
//! caught on the first launch after it, not when a reader misbehaves.
//!
//! The sample takes the first `SCAN` entries in hash order (which mixes
//! every kind of file) and keeps up to `PER_KIND` of each kind, a kind being
//! a file's first four bytes (its magic). Each sample keeps its size, CRC and
//! first `PREFIX` bytes. A check compares them:
//!
//! - same CRC: unchanged, nothing read;
//! - new CRC, same leading bytes: an ordinary content patch;
//! - new leading bytes: the file's header changed, likely a format change;
//! - gone: the patch removed or renamed it;
//! - a kind of file in the new sample that the old one never had.

use crate::Install;
use std::collections::{BTreeMap, HashMap};

pub const SCAN: usize = 4000;
pub const PER_KIND: usize = 3;
pub const PREFIX: usize = 16;
/// Leading bytes compared to tell a format change from a content change.
pub const HEADER: usize = 8;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sample {
    pub hash: u64,
    pub size: u32,
    pub crc: u32,
    pub prefix: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Finding {
    Gone {
        hash: u64,
    },
    ContentChanged {
        hash: u64,
    },
    HeaderChanged {
        hash: u64,
        before: Vec<u8>,
        after: Vec<u8>,
    },
    Unreadable {
        hash: u64,
        error: String,
    },
    NewKind {
        magic: [u8; 4],
        example: u64,
    },
}

fn magic(prefix: &[u8]) -> [u8; 4] {
    let mut m = [0u8; 4];
    let n = prefix.len().min(4);
    m[..n].copy_from_slice(&prefix[..n]);
    m
}

/// Takes the sample from an install.
pub fn sample(i: &Install) -> Vec<Sample> {
    let mut hashes: Vec<u64> = i.iter().map(|(h, _)| *h).collect();
    hashes.sort_unstable();
    let mut per: HashMap<[u8; 4], usize> = HashMap::new();
    let mut out = vec![];
    for h in hashes.into_iter().take(SCAN) {
        let Some(key) = i.content_key(h) else {
            continue;
        };
        let Some(Ok(prefix)) = i.read_hash_prefix(h, PREFIX) else {
            continue;
        };
        let n = per.entry(magic(&prefix)).or_default();
        if *n >= PER_KIND {
            continue;
        }
        *n += 1;
        out.push(Sample {
            hash: h,
            size: key.size,
            crc: key.crc,
            prefix: prefix.into_owned(),
        });
    }
    out
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    (0..s.len())
        .step_by(2)
        .map(|i| s.get(i..i + 2).and_then(|x| u8::from_str_radix(x, 16).ok()))
        .collect()
}

/// One line per sample: hash, size, CRC, leading bytes (hex, tab-separated).
pub fn to_text(samples: &[Sample]) -> String {
    samples
        .iter()
        .map(|s| {
            format!(
                "{:016x}\t{}\t{:08x}\t{}\n",
                s.hash,
                s.size,
                s.crc,
                hex(&s.prefix)
            )
        })
        .collect()
}

pub fn parse(text: &str) -> Vec<Sample> {
    text.lines()
        .filter_map(|l| {
            let f: Vec<_> = l.split('\t').collect();
            let [h, size, crc, prefix] = f.as_slice() else {
                return None;
            };
            Some(Sample {
                hash: u64::from_str_radix(h, 16).ok()?,
                size: size.parse().ok()?,
                crc: u32::from_str_radix(crc, 16).ok()?,
                prefix: unhex(prefix)?,
            })
        })
        .collect()
}

/// Compares an install with a recorded sample.
pub fn check(i: &Install, recorded: &[Sample]) -> Vec<Finding> {
    let mut out = vec![];
    for s in recorded {
        let Some(key) = i.content_key(s.hash) else {
            out.push(Finding::Gone { hash: s.hash });
            continue;
        };
        if key.crc == s.crc && key.size == s.size {
            continue;
        }
        match i.read_hash_prefix(s.hash, PREFIX) {
            Some(Ok(now)) => {
                let n = HEADER.min(now.len()).min(s.prefix.len());
                if now[..n] != s.prefix[..n] || (now.len() < HEADER) != (s.prefix.len() < HEADER) {
                    out.push(Finding::HeaderChanged {
                        hash: s.hash,
                        before: s.prefix.clone(),
                        after: now.into_owned(),
                    });
                } else {
                    out.push(Finding::ContentChanged { hash: s.hash });
                }
            }
            Some(Err(e)) => out.push(Finding::Unreadable {
                hash: s.hash,
                error: e.to_string(),
            }),
            None => out.push(Finding::Gone { hash: s.hash }),
        }
    }
    // A changed header already reported above isn't also a new kind of file.
    let mut known: std::collections::HashSet<[u8; 4]> =
        recorded.iter().map(|s| magic(&s.prefix)).collect();
    for f in &out {
        if let Finding::HeaderChanged { after, .. } = f {
            known.insert(magic(after));
        }
    }
    let mut new: BTreeMap<[u8; 4], u64> = BTreeMap::new();
    for s in sample(i) {
        let m = magic(&s.prefix);
        if !known.contains(&m) {
            new.entry(m).or_insert(s.hash);
        }
    }
    out.extend(
        new.into_iter()
            .map(|(magic, example)| Finding::NewKind { magic, example }),
    );
    out
}

impl Finding {
    /// A format change or a read failure: something a reader may now get wrong.
    pub fn is_warning(&self) -> bool {
        matches!(
            self,
            Finding::HeaderChanged { .. } | Finding::Unreadable { .. } | Finding::NewKind { .. }
        )
    }

    pub fn describe(&self, i: &Install) -> String {
        let name = |h: &u64| {
            i.name(*h)
                .map_or_else(|| format!("{h:016x}"), str::to_string)
        };
        match self {
            Finding::Gone { hash } => format!("gone: {}", name(hash)),
            Finding::ContentChanged { hash } => format!("patched: {}", name(hash)),
            Finding::HeaderChanged {
                hash,
                before,
                after,
            } => {
                format!(
                    "FORMAT CHANGED? {}: header {} -> {}",
                    name(hash),
                    hex(before),
                    hex(after)
                )
            }
            Finding::Unreadable { hash, error } => format!("UNREADABLE {}: {error}", name(hash)),
            Finding::NewKind { magic, example } => {
                format!(
                    "NEW KIND of file {:?} ({}), e.g. {}",
                    String::from_utf8_lossy(magic),
                    hex(magic),
                    name(example)
                )
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{hash::file_hash, myp, tests::tempdir};

    fn install(files: &[(&str, &[u8])]) -> (tempdir::Dir, Install) {
        let dir = tempdir::Dir::new();
        std::fs::create_dir_all(dir.0.join("Assets")).unwrap();
        let built: Vec<_> = files
            .iter()
            .map(|(p, d)| (file_hash(p), *d, true))
            .collect();
        std::fs::write(dir.0.join("Assets/a.tor"), myp::build(&built)).unwrap();
        let i = Install::open(&dir.0).unwrap();
        i.set_override_dir(None);
        (dir, i)
    }

    #[test]
    fn tells_a_format_change_from_a_patch() {
        let (_a, before) = install(&[
            ("/m.mat", b"<Material> one"),
            ("/a.jba", b"JBA\x01 version 1 data"),
            ("/s.stb", b"STB\x00 strings"),
            ("/old", b"OLD!"),
        ]);
        let recorded = parse(&to_text(&sample(&before)));
        assert_eq!(recorded.len(), 4);
        assert!(check(&before, &recorded).is_empty());
        let (_b, after) = install(&[
            ("/m.mat", b"<Material> two, retuned"),
            ("/a.jba", b"JBA\x02 version 2 data"),
            ("/s.stb", b"STB\x00 strings"),
            ("/new", b"WEM5 audio"),
        ]);
        let f = check(&after, &recorded);
        assert!(f.contains(&Finding::ContentChanged {
            hash: file_hash("/m.mat")
        }));
        assert!(f.iter().any(
            |x| matches!(x, Finding::HeaderChanged { hash, .. } if *hash == file_hash("/a.jba"))
        ));
        assert!(f.contains(&Finding::Gone {
            hash: file_hash("/old")
        }));
        assert!(
            f.iter()
                .any(|x| matches!(x, Finding::NewKind { magic, .. } if magic == b"WEM5"))
        );
        assert_eq!(f.len(), 4, "the unchanged string table isn't mentioned");
    }
}
