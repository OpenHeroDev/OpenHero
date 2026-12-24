//! A SWTOR install as one read-only file system, read in place.
//!
//! - **Nothing is extracted.** Each `.tor` is memory-mapped. Opening an
//!   install reads only the archives' file tables. A stored file is handed
//!   out as a slice of the map (no copy); a compressed one is inflated in
//!   memory when asked for, that file alone, and never written to disk.
//! - **Update-aware.** Every archive has a fingerprint, so a game patch is
//!   seen at start-up (`changes_since`) and anything cached from the old
//!   files (converted models, shader caches) is keyed by content, not by
//!   where an entry sat in an archive (`ContentKey`).
//!
//! - **Override folder for mods** (as KOTOR's `Override`): a loose file
//!   there wins over every archive. It lives in OpenHero's own data folder,
//!   never inside the game's install, which stays read-only. See `overrides`.
//!
//! Modelled on kjk's `vfs` crate: find the install, index archives, resolve.

pub mod cache;
pub mod hash;
pub mod known;
pub mod myp;
pub mod overlay;
pub mod overrides;
pub mod package;
pub mod priority;

use memmap2::Mmap;
use std::borrow::Cow;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// Where a hash lives.
#[derive(Debug, Clone)]
pub struct Located {
    pub archive: u16,
    pub entry: myp::CompactEntry,
}

/// What an entry holds, independent of which archive or offset it is at.
/// Key derived caches by this: a patch that only moves files keeps them,
/// and one that changes a file invalidates exactly that file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ContentKey {
    pub hash: u64,
    pub crc: u32,
    pub size: u32,
}

impl Located {
    pub fn content_key(&self, hash: u64) -> ContentKey {
        ContentKey {
            hash,
            crc: self.entry.crc,
            size: self.entry.size,
        }
    }
}

/// An archive's identity on disk: changes whenever the game patches it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Fingerprint {
    pub len: u64,
    pub modified: u64,
    pub tables: u64,
}

/// Something about the install this reader has not been checked against.
/// Reported, never fatal, so an update degrades instead of breaking.
#[derive(Debug, Clone)]
pub enum Notice {
    UnknownArchiveVersion {
        archive: PathBuf,
        version: u32,
    },
    Unreadable {
        archive: PathBuf,
        error: String,
    },
    /// An archive whose file table points past its end: the launcher was
    /// interrupted, or is patching it now. Skipped: finish the patch (with
    /// OpenHero closed) and start again.
    Incomplete {
        archive: PathBuf,
        short_by: u64,
    },
    /// A flat override file whose name matches several game files: move it
    /// into the folders of the one it replaces.
    OverrideAmbiguous {
        file: PathBuf,
        candidates: Vec<String>,
    },
    /// A flat override file that matches no known game file (or no hash
    /// dictionary is loaded yet). It is ignored.
    OverrideUnmatched {
        file: PathBuf,
    },
    /// A `mod.txt` this reader cannot make sense of: a bad line, or no `id`.
    /// That package is left out, and the others still load.
    PackageBroken {
        dir: PathBuf,
        /// 1-based line, or 0 when the whole file is at fault.
        line: usize,
        message: String,
    },
    /// Two packages claim one id. The first by folder name loads.
    PackageDuplicateId {
        id: String,
        dirs: Vec<PathBuf>,
    },
    /// A package needs one that is not present. It is left out.
    PackageMissingRequires {
        id: String,
        missing: Vec<String>,
    },
    /// `after` edges that go round in a circle. Those packages are then
    /// ordered by id, so the same folder still plays the same.
    PackageOrderCycle {
        ids: Vec<String>,
    },
    /// A package calling itself cosmetic while carrying `records/` or
    /// `data/`, which hold values the sim reads.
    PackageCosmeticButSim {
        id: String,
    },
    /// A package's `id` is not its folder's name. The id is the identity and
    /// the package loads; the notice names both, so a renamed folder is
    /// noticed rather than silently splitting one mod into two.
    PackageIdMismatch {
        dir: PathBuf,
        id: String,
        folder: String,
    },
    /// A `records/*.txt` line that cannot be read. The line is skipped, the
    /// rest of the file still applies.
    OverlayBroken {
        file: PathBuf,
        line: usize,
        message: String,
    },
    /// An overlay with no `check` line: it follows a patch blindly. Worth
    /// knowing, not worth failing over.
    OverlayUnguarded {
        file: PathBuf,
    },
    /// A `look` line naming a file its package's `looks/` does not have: the
    /// restyle is skipped, so the record keeps its own look.
    LookMissing {
        file: PathBuf,
        /// 1-based line of the `look`, in `file`.
        line: usize,
        /// The name the line gave.
        look: String,
    },
    /// A `look` naming a file in `looks/` that cannot be read: not text, or
    /// denied by its permissions. Nothing is worn, rather than an empty
    /// restyle quietly changing nothing.
    LookUnreadable {
        file: PathBuf,
        /// 1-based line of the `look`, in `file`.
        line: usize,
        /// The name the line gave.
        look: String,
        /// Why it could not be read.
        message: String,
    },
}

impl Notice {
    /// Whether this is something to fix before playing. A folder renamed
    /// away from its mod id, and an overlay that is honest about having no
    /// guard, are said and not failed on: `tor check` prints them as notes
    /// and exits 0.
    pub fn is_warning(&self) -> bool {
        !matches!(
            self,
            Notice::PackageIdMismatch { .. } | Notice::OverlayUnguarded { .. }
        )
    }

    /// The notice as one line of prose, for `tor check` to print. It is read
    /// by a mod author, not by this crate's tests, so nothing here shows a
    /// Rust field name: the file (and line) comes first, then what is wrong,
    /// then what happens because of it.
    pub fn describe(&self) -> String {
        match self {
            Notice::UnknownArchiveVersion { archive, version } => format!(
                "{}: archive version {version}, which this reader has not been checked against",
                archive.display()
            ),
            Notice::Unreadable { archive, error } => {
                format!("{}: cannot be read ({error})", archive.display())
            }
            Notice::Incomplete { archive, short_by } => format!(
                "{}: its file table points {short_by} bytes past the end; finish the patch with OpenHero closed",
                archive.display()
            ),
            Notice::OverrideAmbiguous { file, candidates } => format!(
                "{}: matches {} game files ({}); move it into the folder of the one it replaces",
                file.display(),
                candidates.len(),
                candidates.join(", ")
            ),
            Notice::OverrideUnmatched { file } => format!(
                "{}: matches no known game file, so it is ignored",
                file.display()
            ),
            Notice::PackageBroken {
                dir,
                line: 0,
                message,
            } => format!("{}: mod.txt: {message}", dir.display()),
            Notice::PackageBroken { dir, line, message } => {
                format!("{}: mod.txt, line {line}: {message}", dir.display())
            }
            Notice::PackageDuplicateId { id, dirs } => {
                let folders: Vec<String> = dirs.iter().map(|d| d.display().to_string()).collect();
                format!(
                    "{id}: {} folders claim this id ({}); the first by folder name loads",
                    dirs.len(),
                    folders.join(", ")
                )
            }
            Notice::PackageMissingRequires { id, missing } => format!(
                "{id}: needs {}, which is not present; left out",
                missing.join(", ")
            ),
            Notice::PackageOrderCycle { ids } => format!(
                "{}: `after` edges form a circle, so these are ordered by id",
                ids.join(", ")
            ),
            Notice::PackageCosmeticButSim { id } => {
                format!("{id}: cosmetic, but carries records/ or data/ that the sim reads")
            }
            Notice::PackageIdMismatch { dir, id, folder } => format!(
                "{}: mod id {id} does not match its folder name {folder}",
                dir.display()
            ),
            Notice::OverlayBroken {
                file,
                line,
                message,
            } => format!(
                "{}: line {line}: {message}; the line is skipped",
                file.display()
            ),
            Notice::OverlayUnguarded { file } => format!(
                "{}: no `check` line, so it follows a patch blindly",
                file.display()
            ),
            Notice::LookMissing { file, line, look } => format!(
                "{}: line {line}: looks/{look} is not in its package; the record keeps its own look",
                file.display()
            ),
            Notice::LookUnreadable {
                file,
                line,
                look,
                message,
            } => format!(
                "{}: line {line}: looks/{look} cannot be read ({message}); nothing is worn",
                file.display()
            ),
        }
    }
}

pub struct Archive {
    pub path: PathBuf,
    pub name: String,
    pub fingerprint: Fingerprint,
    pub header: myp::Header,
    map: Mmap,
}

pub struct Install {
    pub root: PathBuf,
    pub archives: Vec<Archive>,
    pub notices: Vec<Notice>,
    index: hash::U64Map<Located>,
    names: hash::U64Map<Box<str>>,
    /// The mod folder, if any, and what it replaces (by name hash).
    pub override_dir: Option<PathBuf>,
    overrides: HashMap<u64, overrides::Loose>,
    override_notices: Vec<Notice>,
    /// Packages in the folder that hold a `mod.txt`, in load order.
    packages: Vec<package::Package>,
    /// What loose files at the folder's own root replace (`_local`): the
    /// anonymous edit, fingerprinted like a package so co-op can name it.
    local_overrides: Option<u64>,
    /// `records/*.txt` layer files, in package load order. Read, not applied:
    /// nothing here decodes the game's records (`docs/MODS.md` §4).
    overlays: Vec<overlay::Layer>,
    /// What each file starts with, so a sweep over every entry does not
    /// open them all. Saved when the install is dropped.
    kinds: std::sync::Mutex<cache::Kinds>,
    /// Each package's `looks/*.txt` and the folder they belong to, in load
    /// order: the appearance records a `look` line names. Read, not parsed:
    /// a slot is `fmt_swtor::appearance`'s business.
    look_files: Vec<(PathBuf, Vec<overlay::LookFile>)>,
}

/// FNV-1a: stable across Rust versions and platforms, unlike std's hasher.
pub(crate) fn fnv(mut h: u64, bytes: &[u8]) -> u64 {
    for b in bytes {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100_0000_01b3);
    }
    h
}

/// The library folders a Steam `libraryfolders.vdf` file lists: the value
/// of each `"path"` line, with the file's doubled backslashes made single.
fn steam_libraries(text: &str) -> Vec<PathBuf> {
    text.lines()
        .filter_map(|line| {
            let mut parts = line.split('"').filter(|part| !part.trim().is_empty());
            match (parts.next(), parts.next()) {
                (Some(key), Some(value)) if key.eq_ignore_ascii_case("path") => {
                    Some(PathBuf::from(value.replace("\\\\", "\\")))
                }
                _ => None,
            }
        })
        .collect()
}

impl Install {
    /// The install named by `OPENHERO_GAME_DIR` (or the older `SWTOR_DIR`),
    /// else the usual Steam / EA folders.
    pub fn find() -> Option<PathBuf> {
        for var in ["OPENHERO_GAME_DIR", "SWTOR_DIR"] {
            if let Ok(p) = std::env::var(var) {
                return Some(PathBuf::from(p));
            }
        }
        let home = std::env::var("HOME").unwrap_or_default();
        let mut places: Vec<PathBuf> = [
            r"C:\Program Files (x86)\Steam\steamapps\common\Star Wars - The Old Republic",
            r"C:\Program Files\EA Games\Star Wars The Old Republic",
            r"C:\Program Files (x86)\Electronic Arts\BioWare\Star Wars - The Old Republic",
            &format!("{home}/.steam/steam/steamapps/common/Star Wars - The Old Republic"),
        ]
        .iter()
        .map(PathBuf::from)
        .collect();
        // Every Steam library the user has added, on any drive. Steam lists
        // them in `libraryfolders.vdf` beside its own `steamapps` folder.
        for steam in [
            format!("{home}/.steam/steam"),
            format!("{home}/.local/share/Steam"),
            r"C:\Program Files (x86)\Steam".to_string(),
        ] {
            let list = Path::new(&steam)
                .join("steamapps")
                .join("libraryfolders.vdf");
            if let Ok(text) = std::fs::read_to_string(list) {
                places.extend(steam_libraries(&text).into_iter().map(|library| {
                    library
                        .join("steamapps")
                        .join("common")
                        .join("Star Wars - The Old Republic")
                }));
            }
        }
        places.into_iter().find(|p| p.join("Assets").is_dir())
    }

    /// Maps every `.tor` in `root/Assets` and reads their file tables.
    /// When two archives hold the same name, the later one (by file name)
    /// wins; confirm against the game's own order.
    pub fn open(root: &Path) -> std::io::Result<Self> {
        // Most archives are in Assets; the client keeps a few of its own
        // (main_gfx_1.tor, for one) in swtor/retailclient.
        let mut paths = vec![];
        for dir in ["Assets", "swtor/retailclient"] {
            let Ok(rd) = std::fs::read_dir(root.join(dir)) else {
                continue;
            };
            paths.extend(
                rd.filter_map(|e| e.ok().map(|e| e.path()))
                    .filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("tor"))),
            );
        }
        if paths.is_empty() && !root.join("Assets").is_dir() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                format!("{}: no Assets folder", root.display()),
            ));
        }
        paths.sort();
        // The tables are the expensive part of opening an install, so they
        // are cached and reused while every archive keeps its size and
        // modification time. A miss parses them again and saves the result.
        let (records, mut pre_maps): (Vec<cache::Record>, Vec<Option<Mmap>>) =
            match cache::load(root, &paths) {
                Some(records) => {
                    let n = records.len();
                    (records, (0..n).map(|_| None).collect())
                }
                None => {
                    let workers = std::thread::available_parallelism()
                        .map(|n| n.get())
                        .unwrap_or(4)
                        .min(paths.len().max(1));
                    let made: Vec<(cache::Record, Option<Mmap>)> = if workers <= 1 {
                        paths
                            .iter()
                            .map(|p| cache::parse_with_map(root, p))
                            .collect()
                    } else {
                        let next = std::sync::atomic::AtomicUsize::new(0);
                        let mut slots: Vec<Option<(cache::Record, Option<Mmap>)>> =
                            (0..paths.len()).map(|_| None).collect();
                        let prio = crate::priority::Inherit::here();
                        let per_worker = std::thread::scope(|scope| {
                            let mut handles = Vec::with_capacity(workers);
                            for _ in 0..workers {
                                handles.push(scope.spawn(|| {
                                    crate::priority::inherit(prio);
                                    let mut out = Vec::new();
                                    loop {
                                        let i =
                                            next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                                        if i >= paths.len() {
                                            break;
                                        }
                                        out.push((i, cache::parse_with_map(root, &paths[i])));
                                    }
                                    out
                                }));
                            }
                            handles
                                .into_iter()
                                .flat_map(|h| h.join().unwrap_or_default())
                                .collect::<Vec<_>>()
                        });
                        for (i, rec) in per_worker {
                            slots[i] = Some(rec);
                        }
                        slots.into_iter().map(|r| r.expect("parsed")).collect()
                    };
                    let (recs, maps): (Vec<_>, Vec<_>) = made.into_iter().unzip();
                    // A parse that lost an archive is used now but not kept: it
                    // would hide that archive's files from every later run.
                    if cache::worth_keeping(&recs) {
                        cache::save(root, &recs);
                    }
                    (recs, maps)
                }
            };
        let total_entries: usize = records
            .iter()
            .map(|r| match r {
                cache::Record::Read { entries, .. } => entries.len(),
                _ => 0,
            })
            .sum();
        let mut me = Install {
            root: root.into(),
            archives: vec![],
            notices: vec![],
            index: hash::U64Map::with_capacity_and_hasher(total_entries, Default::default()),
            names: hash::U64Map::default(),
            override_dir: overrides::default_dir(),
            overrides: HashMap::new(),
            override_notices: vec![],
            packages: vec![],
            local_overrides: None,
            overlays: vec![],
            kinds: std::sync::Mutex::new(cache::Kinds::lazy(root)),
            look_files: vec![],
        };
        for ((p, record), pre_map) in paths.iter().zip(records).zip(pre_maps.drain(..)) {
            match record {
                cache::Record::Read {
                    len,
                    modified,
                    version,
                    bom,
                    tables,
                    entries,
                    ..
                } => {
                    let map = match pre_map {
                        Some(m) => m,
                        None => match myp::map(p) {
                            Ok(m) => m,
                            Err(e) => {
                                me.notices.push(Notice::Unreadable {
                                    archive: p.clone(),
                                    error: e.to_string(),
                                });
                                continue;
                            }
                        },
                    };
                    if !myp::KNOWN_VERSIONS.contains(&version) {
                        me.notices.push(Notice::UnknownArchiveVersion {
                            archive: p.clone(),
                            version,
                        });
                    }
                    let i =
                        u16::try_from(me.archives.len()).expect("archive count exceeds u16::MAX");
                    for entry in entries {
                        me.index.insert(
                            entry.hash,
                            Located {
                                archive: i,
                                entry: entry.into(),
                            },
                        );
                    }
                    me.archives.push(Archive {
                        path: p.clone(),
                        name: p
                            .file_name()
                            .map_or_else(String::new, |n| n.to_string_lossy().into_owned()),
                        fingerprint: Fingerprint {
                            len,
                            modified,
                            tables,
                        },
                        header: myp::Header { version, bom },
                        map,
                    });
                }
                cache::Record::Incomplete { short_by, .. } => {
                    me.notices.push(Notice::Incomplete {
                        archive: p.clone(),
                        short_by,
                    });
                }
                cache::Record::Unreadable { error, .. } => {
                    me.notices.push(Notice::Unreadable {
                        archive: p.clone(),
                        error,
                    });
                }
            }
        }
        me.rescan_overrides();
        Ok(me)
    }

    /// Uses `dir` as the mod folder (or none), and scans it.
    pub fn set_override_dir(&mut self, dir: Option<PathBuf>) {
        self.override_dir = dir;
        self.rescan_overrides();
    }

    /// Reads the mod folder again: after a player adds or removes mods, or
    /// after loading names (flat files are matched by name). Cheap enough
    /// to call whenever the folder changes.
    pub fn rescan_overrides(&mut self) {
        self.notices.retain(|n| {
            !matches!(
                n,
                Notice::OverrideAmbiguous { .. }
                    | Notice::OverrideUnmatched { .. }
                    | Notice::PackageBroken { .. }
                    | Notice::PackageDuplicateId { .. }
                    | Notice::PackageMissingRequires { .. }
                    | Notice::PackageOrderCycle { .. }
                    | Notice::PackageCosmeticButSim { .. }
                    | Notice::PackageIdMismatch { .. }
                    | Notice::OverlayBroken { .. }
                    | Notice::OverlayUnguarded { .. }
                    | Notice::LookMissing { .. }
                    | Notice::LookUnreadable { .. }
            )
        });
        let (scanned, mut packages, package_notices) = match &self.override_dir {
            Some(d) => {
                let scanned = overrides::scan(d, &self.names);
                let (packages, notices) = package::scan(d);
                (scanned, packages, notices)
            }
            None => (overrides::Scan::default(), vec![], vec![]),
        };
        let overrides::Scan {
            files,
            local,
            mut notices,
            packages: file_rows,
        } = scanned;
        notices.extend(package_notices);
        // Each package read once: its `files/` rows and its `records/*.txt`
        // fold into the number co-op compares, and its overlays are what
        // `tor check` reports. An overlay-only mod is a mod like any other.
        let mut overlays = vec![];
        let mut look_files = vec![];
        for p in &mut packages {
            let found = overlay::scan(&p.dir.join("records"));
            let looks = overlay::looks(&p.dir.join("looks"));
            for parsed in &found.files {
                for problem in &parsed.problems {
                    notices.push(Notice::OverlayBroken {
                        file: parsed.file.clone(),
                        line: problem.line,
                        message: problem.message.clone(),
                    });
                }
                let Some(layer) = &parsed.layer else {
                    continue;
                };
                if !layer.guarded() {
                    notices.push(Notice::OverlayUnguarded {
                        file: layer.file.clone(),
                    });
                }
                // A `look` that names nothing would silently change nothing,
                // so the file it names, and whether it can be read, are
                // checked beside its own overlay.
                for look in &layer.looks {
                    match looks.files.iter().find(|file| file.name == look.file) {
                        None => notices.push(Notice::LookMissing {
                            file: layer.file.clone(),
                            line: look.line,
                            look: look.file.clone(),
                        }),
                        Some(file) => {
                            if let Err(message) = &file.text {
                                notices.push(Notice::LookUnreadable {
                                    file: layer.file.clone(),
                                    line: look.line,
                                    look: look.file.clone(),
                                    message: message.clone(),
                                });
                            }
                        }
                    }
                }
            }
            let mut rows = file_rows
                .iter()
                .find(|(dir, _)| dir == &p.dir)
                .map_or_else(Vec::new, |(_, rows)| rows.clone());
            rows.extend(found.rows);
            rows.extend(looks.rows);
            if !rows.is_empty() {
                rows.sort();
                p.fingerprint = overrides::fold(&rows);
            }
            if !looks.files.is_empty() {
                look_files.push((p.dir.clone(), looks.files));
            }
            overlays.extend(found.files.into_iter().filter_map(|parsed| parsed.layer));
        }
        self.overrides = files;
        self.local_overrides = local;
        self.packages = packages;
        self.overlays = overlays;
        self.look_files = look_files;
        self.override_notices = notices.clone();
        self.notices.extend(notices);
    }

    /// Every file the mod folder replaces or adds: (hash, the loose file).
    pub fn overridden(&self) -> impl Iterator<Item = (&u64, &overrides::Loose)> {
        self.overrides.iter()
    }

    /// The mod folder's packages, in load order (`package::scan`).
    pub fn packages(&self) -> &[package::Package] {
        &self.packages
    }

    /// The `records/*.txt` layers, in package load order. They are read but
    /// not applied: no reader hands this crate a record's fields yet, and the
    /// field names a path uses are the record reader's to resolve.
    pub fn overlays(&self) -> &[overlay::Layer] {
        &self.overlays
    }

    /// Each package's `looks/*.txt` under the folder they were read from, in
    /// package load order: what a `look` line names, for
    /// `swtor_world::looks::apply` to wear over a record's appearance. A
    /// package with no `looks/` is not listed.
    pub fn looks(&self) -> &[(PathBuf, Vec<overlay::LookFile>)] {
        &self.look_files
    }

    /// Each mod and what it changes: packages in load order, then `_local`
    /// for loose files at the folder's own root. This is the comparison co-op
    /// needs to name the mods that differ (`package::differing`) instead of
    /// only saying the sets do.
    pub fn mods(&self) -> Vec<(&str, u64)> {
        let mut out: Vec<(&str, u64)> = self
            .packages
            .iter()
            .map(|p| (p.id(), p.fingerprint))
            .collect();
        if let Some(fp) = self.local_overrides {
            out.push(("_local", fp));
        }
        out
    }

    /// What a hash holds, from the mod folder if a mod replaces it. Key
    /// caches by this, so removing a mod brings the original back.
    pub fn content_key(&self, h: u64) -> Option<ContentKey> {
        if let Some(o) = self.overrides.get(&h) {
            return Some(ContentKey {
                hash: h,
                crc: o.checksum,
                size: o.size,
            });
        }
        self.index.get(&h).map(|l| l.content_key(h))
    }

    /// Archives whose size or modification time changed since they were
    /// opened: the launcher is patching. The game should check this before
    /// loading an area and every few seconds, and if anything is listed,
    /// stop reading those archives and ask the player to restart.
    pub fn changed_on_disk(&self) -> Vec<&Path> {
        self.archives
            .iter()
            .filter(|a| {
                let Ok(meta) = std::fs::metadata(&a.path) else {
                    return true;
                };
                let modified = meta
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map_or(0, |d| d.as_secs());
                meta.len() != a.fingerprint.len || modified != a.fingerprint.modified
            })
            .map(|a| a.path.as_path())
            .collect()
    }

    /// Archives added, removed or changed since a saved manifest
    /// (`manifest()` from an earlier run). Empty means nothing patched.
    pub fn changes_since(&self, old: &str) -> Vec<String> {
        let parse = |t: &str| -> HashMap<String, String> {
            t.lines()
                .filter_map(|l| l.split_once('\t'))
                .map(|(a, b)| (a.to_string(), b.to_string()))
                .collect()
        };
        let (before, now) = (parse(old), parse(&self.manifest()));
        let mut out: Vec<String> = now
            .iter()
            .filter_map(|(name, f)| match before.get(name) {
                None => Some(format!("added {name}")),
                Some(g) if g != f => Some(format!("changed {name}")),
                _ => None,
            })
            .collect();
        out.extend(
            before
                .keys()
                .filter(|n| !now.contains_key(*n))
                .map(|n| format!("removed {n}")),
        );
        out.sort();
        out
    }

    /// One line per archive (and one for the mod folder, if it holds
    /// anything): name, tab, fingerprint. Save it after a run.
    pub fn manifest(&self) -> String {
        let mut out: String = self
            .archives
            .iter()
            .map(|a| format!("{}\t{}\n", a.name, fingerprint_text(&a.fingerprint)))
            .collect();
        // Mods change what the game reads too: co-op peers and caches must see it.
        if !self.overrides.is_empty() {
            out += &format!(
                "override\t{:016x}\n",
                overrides::fingerprint(&self.overrides)
            );
        }
        // One line per mod, so a peer (or a saved run) can name what differs
        // and an added or removed mod is a change like any other.
        for (id, fp) in self.mods() {
            out += &format!("mod.{id}\t{fp:016x}\n");
        }
        out
    }

    /// Loads a hash dictionary: one path per line (a `#` line is a comment).
    /// The common community format is `ph#sh#path#crc`; both are accepted.
    /// Names are only ever looked up by hash, so a dictionary from an older
    /// patch still names every file that kept its path.
    pub fn load_names(&mut self, text: &str) -> usize {
        if text.is_empty() {
            self.rescan_overrides();
            return 0;
        }
        let est_lines = text.as_bytes().iter().filter(|&&b| b == b'\n').count() + 1;
        self.names.reserve(est_lines);
        let mut n = 0;
        for line in text.lines() {
            let mut parts = line.split('#');
            let first = parts.next().unwrap_or("");
            let path = match (parts.next(), parts.next()) {
                (Some(_), Some(path)) => path,
                (None, _) if !first.is_empty() => first,
                _ => continue,
            };
            self.names.insert(hash::file_hash(path), Box::from(path));
            n += 1;
        }
        self.rescan_overrides();
        n
    }

    /// Hashes in the archives that no loaded name accounts for: what a new
    /// patch added, or what the dictionary is missing.
    pub fn unnamed(&self) -> impl Iterator<Item = u64> + '_ {
        self.index
            .keys()
            .copied()
            .filter(|h| !self.names.contains_key(h))
    }

    /// Files in the game's archives (mods that only add files not counted).
    pub fn len(&self) -> usize {
        self.index.len()
    }
    pub fn is_empty(&self) -> bool {
        self.index.is_empty()
    }
    pub fn name(&self, h: u64) -> Option<&str> {
        self.names.get(&h).map(|s| s.as_ref())
    }
    pub fn archive_path(&self, i: impl Into<usize>) -> &Path {
        &self.archives[i.into()].path
    }
    pub fn iter(&self) -> impl Iterator<Item = (&u64, &Located)> {
        self.index.iter()
    }

    /// Every file's hash, in the order the files sit in their archives.
    ///
    /// A sweep over the whole install reads each file's first bytes, and in
    /// hash order that is a random jump for every one of 800,000 entries:
    /// minutes on a slow drive, and a page fault per entry. Archive by
    /// archive and offset by offset the same reads run forward through each
    /// mapped file, where the kernel can read ahead.
    pub fn sweep_order(&self) -> Vec<u64> {
        let mut all: Vec<(u16, u64, u64)> = self
            .index
            .iter()
            .map(|(h, l)| (l.archive, l.entry.offset, *h))
            .collect();
        all.sort_unstable();
        all.into_iter().map(|(_, _, h)| h).collect()
    }
    /// Where a file sits. The path may be written with either slash and
    /// with or without the leading one (see [`hash::game_path`]).
    pub fn locate(&self, path: &str) -> Option<&Located> {
        self.index.get(&hash::game_path_hash(path))
    }

    /// A file's contents: the mod folder's copy if there is one, else the
    /// archives', read in place.
    pub fn read_hash(&self, h: u64) -> Option<Result<Cow<'_, [u8]>, myp::Error>> {
        if let Some(o) = self.overrides.get(&h) {
            return Some(o.read().map(Cow::Owned));
        }
        let l = self.index.get(&h)?;
        let entry = l.entry.with_hash(h);
        Some(myp::read(
            &self.archives[usize::from(l.archive)].map,
            &entry,
        ))
    }
    /// A file's contents by path. The path may be written with either
    /// slash and with or without the leading one (see [`hash::game_path`]).
    pub fn read(&self, path: &str) -> Option<Result<Cow<'_, [u8]>, myp::Error>> {
        self.read_hash(hash::game_path_hash(path))
    }
    /// The first `n` bytes of a file by hash (the mod folder's copy first).
    ///
    /// A sweep only wants to know what a file starts with. Those four bytes
    /// are remembered, so the second sweep over 800,000 entries reads the
    /// handful that match and none of the rest.
    pub fn read_hash_prefix(&self, h: u64, n: usize) -> Option<Result<Cow<'_, [u8]>, myp::Error>> {
        if n <= 4
            && let Some(l) = self.index.get(&h)
            && !self.overrides.contains_key(&h)
            && l.entry.size >= 4
        {
            let (crc, size) = (l.entry.crc, l.entry.size);
            if let Ok(mut kinds) = self.kinds.lock()
                && let Some(magic) = kinds.get(h, crc, size)
            {
                return Some(Ok(Cow::Owned(magic[..n].to_vec())));
            }
            let read = self.read_hash_prefix_raw(h, n);
            if let Some(Ok(bytes)) = &read
                && bytes.len() >= 4
                && let Ok(mut kinds) = self.kinds.lock()
            {
                let magic: [u8; 4] = bytes[..4].try_into().unwrap();
                kinds.put(h, crc, size, magic);
                kinds.maybe_save();
            }
            return read;
        }
        self.read_hash_prefix_raw(h, n)
    }

    /// Returns the first 4 magic bytes of a file by hash without heap allocation on cache hits.
    pub fn read_hash_magic(&self, h: u64) -> Option<[u8; 4]> {
        if let Some(o) = self.overrides.get(&h) {
            let bytes = o.read_prefix(4).ok()?;
            return bytes.get(..4).and_then(|b| b.try_into().ok());
        }
        let l = self.index.get(&h)?;
        if l.entry.size < 4 {
            return None;
        }
        let (crc, size) = (l.entry.crc, l.entry.size);
        if let Ok(mut kinds) = self.kinds.lock()
            && let Some(magic) = kinds.get(h, crc, size)
        {
            return Some(magic);
        }
        let entry = l.entry.with_hash(h);
        let bytes = myp::read_prefix(&self.archives[usize::from(l.archive)].map, &entry, 4).ok()?;
        let magic: [u8; 4] = bytes.get(..4)?.try_into().ok()?;
        if let Ok(mut kinds) = self.kinds.lock() {
            kinds.put(h, crc, size, magic);
            kinds.maybe_save();
        }
        Some(magic)
    }

    fn read_hash_prefix_raw(&self, h: u64, n: usize) -> Option<Result<Cow<'_, [u8]>, myp::Error>> {
        if let Some(o) = self.overrides.get(&h) {
            return Some(o.read_prefix(n).map(Cow::Owned));
        }
        let l = self.index.get(&h)?;
        let entry = l.entry.with_hash(h);
        Some(myp::read_prefix(
            &self.archives[usize::from(l.archive)].map,
            &entry,
            n,
        ))
    }

    /// The first `n` bytes only: for checking a file's magic and version.
    pub fn read_prefix(&self, path: &str, n: usize) -> Option<Result<Cow<'_, [u8]>, myp::Error>> {
        let h = hash::game_path_hash(path);
        if let Some(o) = self.overrides.get(&h) {
            return Some(o.read_prefix(n).map(Cow::Owned));
        }
        let l = self.index.get(&h)?;
        let entry = l.entry.with_hash(h);
        Some(myp::read_prefix(
            &self.archives[usize::from(l.archive)].map,
            &entry,
            n,
        ))
    }
    /// Flushes any pending entries in the archive-prefix (`kinds-*.bin`) cache to disk.
    pub fn save_kinds(&self) {
        if let Ok(mut kinds) = self.kinds.lock() {
            kinds.save();
        }
    }

    fn clip_names_stamp(&self) -> u64 {
        let mut entries: Vec<(&str, u64, u64, u64)> = self
            .archives
            .iter()
            .filter(|a| a.name.to_ascii_lowercase().contains("anim"))
            .map(|a| {
                (
                    a.name.as_str(),
                    a.fingerprint.len,
                    a.fingerprint.modified,
                    a.fingerprint.tables,
                )
            })
            .collect();
        if entries.is_empty() {
            entries = self
                .archives
                .iter()
                .map(|a| {
                    (
                        a.name.as_str(),
                        a.fingerprint.len,
                        a.fingerprint.modified,
                        a.fingerprint.tables,
                    )
                })
                .collect();
        }
        entries.sort_unstable();
        let mut h = 0xcbf2_9ce4_8422_2325_u64;
        for (name, len, modified, tables) in entries {
            h = fnv(h, name.as_bytes());
            h = fnv(h, &len.to_le_bytes());
            h = fnv(h, &modified.to_le_bytes());
            h = fnv(h, &tables.to_le_bytes());
        }
        h
    }

    /// Loads the cached `game_clip_names` list if the animation archives are unchanged and no overrides are active.
    pub fn load_clip_names_cache(&self) -> Option<String> {
        if !self.overrides.is_empty() {
            return None;
        }
        cache::load_clip_names(&self.root, self.clip_names_stamp())
    }

    /// Saves the `game_clip_names` list for future launches unless overrides are active.
    pub fn save_clip_names_cache(&self, text: &str) {
        if !self.overrides.is_empty() {
            return;
        }
        cache::save_clip_names(&self.root, self.clip_names_stamp(), text);
    }
}

impl Drop for Install {
    fn drop(&mut self) {
        self.save_kinds();
    }
}

fn fingerprint_text(f: &Fingerprint) -> String {
    format!("{}:{}:{:016x}", f.len, f.modified, f.tables)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[test]
    fn steam_libraries_reads_every_path_line() {
        let text = "\"libraryfolders\"\n{\n\t\"0\"\n\t{\n\t\t\"path\"\t\t\"/home/me/.local/share/Steam\"\n\t\t\"label\"\t\t\"\"\n\t}\n\t\"1\"\n\t{\n\t\t\"path\"\t\t\"D:\\\\Games\\\\SteamLibrary\"\n\t}\n}\n";
        assert_eq!(
            steam_libraries(text),
            vec![
                PathBuf::from("/home/me/.local/share/Steam"),
                PathBuf::from(r"D:\Games\SteamLibrary"),
            ]
        );
    }

    fn install(files: &[(&str, &[u8], bool)]) -> (tempdir::Dir, Install) {
        let dir = tempdir::Dir::new();
        std::fs::create_dir_all(dir.0.join("Assets")).unwrap();
        let built: Vec<_> = files
            .iter()
            .map(|(p, d, z)| (hash::file_hash(p), *d, *z))
            .collect();
        std::fs::write(dir.0.join("Assets/main_test_1.tor"), myp::build(&built)).unwrap();
        let mut i = Install::open(&dir.0).unwrap();
        i.set_override_dir(None);
        (dir, i)
    }

    #[test]
    fn reads_in_place() {
        let (_d, i) = install(&[
            ("/resources/a.stb", b"stored", false),
            ("/resources/b.mat", &[1u8; 500], true),
        ]);
        assert!(matches!(
            i.read("/resources/A.stb").unwrap().unwrap(),
            Cow::Borrowed(b"stored")
        ));
        assert_eq!(i.read("/resources/b.mat").unwrap().unwrap().len(), 500);
        assert!(i.read("/resources/missing").is_none());
        assert!(i.notices.is_empty());
    }

    #[test]
    fn sees_a_patch() {
        let (_d, a) = install(&[("/x", b"one", false)]);
        let (_e, b) = install(&[("/x", b"two", false)]);
        let (_f, c) = install(&[("/x", b"one", false)]);
        assert!(c.changes_since(&a.manifest()).is_empty());
        assert_eq!(
            b.changes_since(&a.manifest()),
            vec!["changed main_test_1.tor"]
        );
        let key = |i: &Install| {
            let h = hash::game_path_hash("/x");
            i.locate("/x").unwrap().content_key(h)
        };
        assert_eq!(key(&a), key(&c));
        assert_ne!(key(&a), key(&b));
        assert_eq!(
            a.changes_since("main_test_1.tor\t0:0:0\nold.tor\t1:1:1\n"),
            vec!["changed main_test_1.tor", "removed old.tor"]
        );
    }

    #[test]
    fn override_folder_wins() {
        let (d, mut i) = install(&[
            ("/resources/art/a.dds", b"original a", false),
            ("/resources/art/x/same.mat", b"x", false),
            ("/resources/art/y/same.mat", b"y", true),
            ("/resources/gfx/b.stb", b"original b", true),
        ]);
        let ov = d.0.join("override");
        std::fs::create_dir_all(ov.join("resources/art/y")).unwrap();
        std::fs::write(ov.join("a.dds"), b"modded a").unwrap(); // flat, KOTOR style
        std::fs::write(ov.join("same.mat"), b"?").unwrap(); // flat but ambiguous
        std::fs::write(ov.join("resources/art/y/same.mat"), b"modded y").unwrap(); // nested
        std::fs::write(
            ov.join(format!(
                "{:016x}.stb",
                hash::file_hash("/resources/gfx/b.stb")
            )),
            b"modded b",
        )
        .unwrap(); // by hash
        std::fs::write(ov.join("nothing.txt"), b"").unwrap();
        let before = i.manifest();
        i.load_names(
            "/resources/art/a.dds\n/resources/art/x/same.mat\n/resources/art/y/same.mat\n",
        );
        i.set_override_dir(Some(ov.clone()));
        let read = |i: &Install, p: &str| i.read(p).unwrap().unwrap().into_owned();
        assert_eq!(read(&i, "/resources/art/a.dds"), b"modded a");
        assert_eq!(
            read(&i, "/resources/art/x/same.mat"),
            b"x",
            "ambiguous flat file replaces neither"
        );
        assert_eq!(read(&i, "/resources/art/y/same.mat"), b"modded y");
        assert_eq!(read(&i, "/resources/gfx/b.stb"), b"modded b");
        assert_eq!(
            &*i.read_prefix("/resources/art/a.dds", 5).unwrap().unwrap(),
            b"modde"
        );
        assert!(i.notices.iter().any(
            |n| matches!(n, Notice::OverrideAmbiguous { candidates, .. } if candidates.len() == 2)
        ));
        assert!(i.notices.iter().any(
            |n| matches!(n, Notice::OverrideUnmatched { file } if file.ends_with("nothing.txt"))
        ));
        assert!(
            i.changes_since(&before)
                .contains(&"added override".to_string())
        );
        let modded = i.content_key(hash::file_hash("/resources/art/a.dds"));
        // Removing the mod brings the original back, with its own cache key.
        std::fs::remove_file(ov.join("a.dds")).unwrap();
        i.rescan_overrides();
        assert_eq!(read(&i, "/resources/art/a.dds"), b"original a");
        assert_ne!(
            modded,
            i.content_key(hash::file_hash("/resources/art/a.dds"))
        );
    }

    #[test]
    fn half_patched_archive_is_skipped() {
        let dir = tempdir::Dir::new();
        std::fs::create_dir_all(dir.0.join("Assets")).unwrap();
        let whole = myp::build(&[(hash::file_hash("/a"), &[9u8; 1000], false)]);
        std::fs::write(dir.0.join("Assets/a.tor"), &whole[..whole.len() - 100]).unwrap();
        let i = Install::open(&dir.0).unwrap();
        assert!(i.is_empty());
        assert!(matches!(
            i.notices[..],
            [Notice::Incomplete { short_by: 100, .. }]
        ));
    }

    // Windows won't let another program grow a mapped file this way either,
    // which is the protection there; the check matters on Unix.
    #[cfg(unix)]
    #[test]
    fn notices_a_patch_while_running() {
        let (d, i) = install(&[("/x", b"one", false)]);
        assert!(i.changed_on_disk().is_empty());
        use std::io::Write;
        let mut f = std::fs::OpenOptions::new()
            .append(true)
            .open(d.0.join("Assets/main_test_1.tor"))
            .unwrap();
        f.write_all(b"more").unwrap();
        assert_eq!(i.changed_on_disk().len(), 1);
    }

    #[test]
    fn mod_packages_are_read_and_their_files_apply() {
        let (d, mut i) = install(&[("/resources/art/a.dds", b"original", false)]);
        let ov = d.0.join("override");
        let files = ov.join("tuning/files/resources/art");
        std::fs::create_dir_all(&files).unwrap();
        std::fs::write(files.join("a.dds"), b"modded").unwrap();
        std::fs::write(
            ov.join("tuning/mod.txt"),
            b"id tuning\nname Tuning\naffects sim\n",
        )
        .unwrap();
        // Not a game path and not an override file: neither may be reported.
        std::fs::write(ov.join("tuning/mod.txt.bak"), b"id tuning\n").unwrap();
        std::fs::create_dir_all(ov.join("tuning/looks")).unwrap();
        std::fs::write(ov.join("tuning/looks/x.txt"), b"slot head 1 -\n").unwrap();
        i.set_override_dir(Some(ov.clone()));
        let read = |i: &Install, p: &str| i.read(p).unwrap().unwrap().into_owned();
        assert_eq!(read(&i, "/resources/art/a.dds"), b"modded");
        assert_eq!(i.packages().len(), 1);
        assert_eq!(i.packages()[0].id(), "tuning");
        assert!(i.notices.is_empty(), "{:?}", i.notices);
        // A broken manifest is a notice, and fixing it clears it on rescan.
        std::fs::write(ov.join("tuning/mod.txt"), b"id Tuning speed fast\n").unwrap();
        i.rescan_overrides();
        assert!(i.packages().is_empty());
        assert!(
            i.notices
                .iter()
                .any(|n| matches!(n, Notice::PackageBroken { message, .. } if message.contains("start with a lower-case"))),
            "{:?}",
            i.notices
        );
        std::fs::write(ov.join("tuning/mod.txt"), b"id tuning\n").unwrap();
        i.rescan_overrides();
        assert_eq!(i.packages().len(), 1);
        assert!(i.notices.is_empty(), "{:?}", i.notices);
    }

    #[test]
    fn each_mod_has_its_own_fingerprint() {
        let (d, mut i) = install(&[
            ("/resources/a.dds", b"original a", false),
            ("/resources/b.dds", b"original b", false),
            ("/resources/c.dds", b"original c", false),
        ]);
        let ov = d.0.join("override");
        let package = |name: &str, file: &str, data: &[u8]| {
            let dir = ov.join(name).join("files/resources");
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join(file), data).unwrap();
            std::fs::write(ov.join(name).join("mod.txt"), format!("id {name}\n")).unwrap();
        };
        package("one", "a.dds", b"mod a");
        package("two", "b.dds", b"mod b");
        // A loose file at the folder's own root is the `_local` edit.
        std::fs::write(
            ov.join(format!("{:016x}.dds", hash::file_hash("/resources/c.dds"))),
            b"mod c",
        )
        .unwrap();
        i.set_override_dir(Some(ov.clone()));
        let mods = i.mods();
        let ids: Vec<&str> = mods.iter().map(|(id, _)| *id).collect();
        assert_eq!(
            ids,
            ["one", "two", "_local"],
            "packages in load order, then the folder's own files"
        );
        let mut distinct: Vec<u64> = mods.iter().map(|(_, fp)| *fp).collect();
        distinct.sort_unstable();
        distinct.dedup();
        assert_eq!(
            distinct.len(),
            3,
            "a mod's number covers its own files, not the whole folder's"
        );
        let before: Vec<(String, u64)> =
            mods.iter().map(|(id, fp)| (id.to_string(), *fp)).collect();
        assert!(
            i.manifest()
                .contains(&format!("mod.one\t{:016x}", i.packages()[0].fingerprint))
        );
        // Changing one mod changes that mod's number, and names it for co-op.
        package("one", "a.dds", b"mod a, second take");
        i.rescan_overrides();
        let after: Vec<(String, u64)> = i
            .mods()
            .iter()
            .map(|(id, fp)| (id.to_string(), *fp))
            .collect();
        fn borrow(list: &[(String, u64)]) -> Vec<(&str, u64)> {
            list.iter().map(|(id, fp)| (id.as_str(), *fp)).collect()
        }
        assert_eq!(
            package::differing(&borrow(&before), &borrow(&after)),
            ["one"]
        );
        // The other mod still reads as its own file, untouched.
        let read = |i: &Install, p: &str| i.read(p).unwrap().unwrap().into_owned();
        assert_eq!(read(&i, "/resources/b.dds"), b"mod b");
        assert_eq!(read(&i, "/resources/a.dds"), b"mod a, second take");
    }

    #[test]
    fn an_overlay_only_mod_is_not_a_stock_game() {
        let (d, mut i) = install(&[("/resources/a.dds", b"a", false)]);
        let ov = d.0.join("override");
        let p = ov.join("tuning");
        std::fs::create_dir_all(p.join("records")).unwrap();
        std::fs::write(p.join("mod.txt"), "id tuning\naffects sim\n").unwrap();
        std::fs::write(
            p.join("records/x.txt"),
            "record abl.one\nset cooldown 12000\n",
        )
        .unwrap();
        i.set_override_dir(Some(ov));
        let mods = |i: &Install| -> Vec<(String, u64)> {
            i.mods()
                .iter()
                .map(|(id, fp)| (id.to_string(), *fp))
                .collect()
        };
        let before = mods(&i);
        assert_eq!(before.len(), 1);
        assert_eq!(before[0].0, "tuning");
        assert_ne!(before[0].1, 0, "a record edit is a mod like any other");
        // Editing the overlay is a different mod, and co-op names it.
        std::fs::write(
            p.join("records/x.txt"),
            "record abl.one\nset cooldown 9000\n",
        )
        .unwrap();
        i.rescan_overrides();
        let after = mods(&i);
        assert_ne!(after[0].1, before[0].1);
        fn borrow(list: &[(String, u64)]) -> Vec<(&str, u64)> {
            list.iter().map(|(id, fp)| (id.as_str(), *fp)).collect()
        }
        assert_eq!(
            package::differing(&borrow(&before), &borrow(&after)),
            ["tuning"],
            "the overlay-only mod is named, not lost in the set"
        );
        // A package carrying neither is still no change at all.
        std::fs::remove_dir_all(p.join("records")).unwrap();
        i.rescan_overrides();
        assert_eq!(i.mods()[0].1, 0);
    }

    #[test]
    fn a_packages_record_overlays_are_read_and_reported() {
        let (d, mut i) = install(&[("/resources/a.dds", b"a", false)]);
        let ov = d.0.join("override");
        let p = ov.join("tuning");
        std::fs::create_dir_all(p.join("records")).unwrap();
        std::fs::write(p.join("mod.txt"), "id tuning\n").unwrap();
        // One broken line: the layer still exists, that line does not.
        std::fs::write(
            p.join("records/broken.txt"),
            "record abl.one\nmake cooldown 1\n",
        )
        .unwrap();
        std::fs::write(
            p.join("records/guarded.txt"),
            "record abl.two\ncheck cooldown 15000\nset cooldown 12000\n",
        )
        .unwrap();
        std::fs::write(p.join("records/README.md"), "not an overlay\n").unwrap();
        i.set_override_dir(Some(ov));
        let records: Vec<&str> = i.overlays().iter().map(|l| l.record.as_str()).collect();
        assert_eq!(records, ["abl.one", "abl.two"], "by file name; .md ignored");
        assert_eq!(
            i.overlays()[0].ops.len(),
            0,
            "the unreadable line is skipped"
        );
        assert!(i.notices.iter().any(|n| matches!(
            n,
            Notice::OverlayBroken { line: 2, message, .. }
                if message.contains("not an overlay line") && n.is_warning()
        )));
        assert!(
            i.notices
                .iter()
                .any(|n| matches!(n, Notice::OverlayUnguarded { file, .. }
                    if file.ends_with("broken.txt") && !n.is_warning())),
            "a guardless overlay is a note: {:?}",
            i.notices
        );
        assert!(!i.notices.iter().any(
            |n| matches!(n, Notice::OverlayUnguarded { file, .. } if file.ends_with("guarded.txt"))
        ));
    }

    #[test]
    fn a_packages_looks_are_read_and_fingerprinted() {
        let (d, mut i) = install(&[]);
        let ov = d.0.join("override");
        let p = ov.join("restyle");
        std::fs::create_dir_all(p.join("looks")).unwrap();
        std::fs::write(p.join("mod.txt"), "id restyle\n").unwrap();
        std::fs::write(p.join("looks/jaesadark.txt"), "body bfn\nslot head 1 -\n").unwrap();
        std::fs::write(p.join("looks/notes.md"), "not a look\n").unwrap();
        i.set_override_dir(Some(ov));
        let looks = i.looks();
        assert_eq!(looks.len(), 1, "{looks:?}");
        assert_eq!(looks[0].0, p, "by the folder its records/ is read from");
        assert_eq!(looks[0].1[0].name, "jaesadark.txt", ".md is not a look");
        let before = i.mods()[0].1;
        assert_ne!(before, 0, "a look-only mod is a mod like any other");
        // The look's text is what the package's number is keyed by.
        std::fs::write(p.join("looks/jaesadark.txt"), "body bfn\nslot head 2 -\n").unwrap();
        i.rescan_overrides();
        assert_ne!(i.mods()[0].1, before);
        assert_eq!(
            i.looks()[0].1[0].text.as_deref(),
            Ok("body bfn\nslot head 2 -\n")
        );
    }

    #[test]
    fn a_look_naming_a_missing_file_is_a_warning() {
        let (d, mut i) = install(&[]);
        let ov = d.0.join("override");
        let p = ov.join("restyle");
        std::fs::create_dir_all(p.join("records")).unwrap();
        std::fs::write(p.join("mod.txt"), "id restyle\n").unwrap();
        std::fs::write(p.join("records/x.txt"), "record npp.one\nlook gone.txt\n").unwrap();
        i.set_override_dir(Some(ov));
        assert!(
            i.notices.iter().any(|n| matches!(
                n,
                Notice::LookMissing { file, line: 2, look }
                    if look.as_str() == "gone.txt" && file.ends_with("x.txt")
            )),
            "{:?}",
            i.notices
        );
        let found = i
            .notices
            .iter()
            .find(|n| matches!(n, Notice::LookMissing { .. }))
            .unwrap();
        assert!(
            found.is_warning(),
            "a missing look is something to fix, not a note"
        );
        // Adding the file the line names settles it.
        std::fs::create_dir_all(p.join("looks")).unwrap();
        std::fs::write(p.join("looks/gone.txt"), "body bfn\n").unwrap();
        i.rescan_overrides();
        assert!(
            !i.notices
                .iter()
                .any(|n| matches!(n, Notice::LookMissing { .. })),
            "{:?}",
            i.notices
        );
    }

    #[test]
    fn a_look_whose_file_cannot_be_read_is_a_warning() {
        let (d, mut i) = install(&[]);
        let ov = d.0.join("override");
        let p = ov.join("restyle");
        std::fs::create_dir_all(p.join("records")).unwrap();
        std::fs::create_dir_all(p.join("looks")).unwrap();
        std::fs::write(p.join("mod.txt"), "id restyle\n").unwrap();
        std::fs::write(p.join("records/x.txt"), "record npp.one\nlook bad.txt\n").unwrap();
        // Not text, so `read_to_string` refuses it instead of reading "".
        std::fs::write(p.join("looks/bad.txt"), [0xff, 0xfe]).unwrap();
        i.set_override_dir(Some(ov));
        assert!(
            i.notices.iter().any(|n| matches!(
                n,
                Notice::LookUnreadable { file, line: 2, look, message }
                    if look.as_str() == "bad.txt" && file.ends_with("x.txt") && !message.is_empty()
            )),
            "{:?}",
            i.notices
        );
        assert!(
            !i.notices
                .iter()
                .any(|n| matches!(n, Notice::LookMissing { .. })),
            "the file is there; it just cannot be read: {:?}",
            i.notices
        );
        let found = i
            .notices
            .iter()
            .find(|n| matches!(n, Notice::LookUnreadable { .. }))
            .unwrap();
        assert!(found.is_warning(), "an unreadable restyle is to be fixed");
    }

    #[test]
    fn a_renamed_folder_and_a_guardless_overlay_are_notes() {
        let (d, mut i) = install(&[]);
        let ov = d.0.join("override");
        let p = ov.join("the-folder");
        std::fs::create_dir_all(p.join("records")).unwrap();
        // `affects sim`: a cosmetic package carrying `records/` is a real
        // notice, which this test does not want mixed in.
        std::fs::write(p.join("mod.txt"), "id other-name\naffects sim\n").unwrap();
        std::fs::write(p.join("records/x.txt"), "record abl.one\nset cooldown 1\n").unwrap();
        i.set_override_dir(Some(ov));
        assert!(
            i.notices
                .iter()
                .any(|n| matches!(n, Notice::PackageIdMismatch { .. })),
            "{:?}",
            i.notices
        );
        assert!(
            !i.notices.iter().any(|n| n.is_warning()),
            "neither is a failure: {:?}",
            i.notices
        );
        // A broken package still is.
        let bad = d.0.join("override/zz-bad");
        std::fs::create_dir_all(&bad).unwrap();
        std::fs::write(bad.join("mod.txt"), "no such key 1\n").unwrap();
        i.rescan_overrides();
        assert!(
            i.notices
                .iter()
                .any(|n| matches!(n, Notice::PackageBroken { .. }) && n.is_warning())
        );
    }

    #[test]
    fn every_notice_describes_itself_in_prose() {
        let overlay = PathBuf::from("/mods/restyle/records/x.txt");
        let dir = PathBuf::from("/mods/restyle");
        let cases = [
            (
                Notice::UnknownArchiveVersion {
                    archive: PathBuf::from("Assets/a.tor"),
                    version: 9,
                },
                "Assets/a.tor: archive version 9, which this reader has not been checked against",
            ),
            (
                Notice::Unreadable {
                    archive: PathBuf::from("Assets/a.tor"),
                    error: "bad header".to_string(),
                },
                "Assets/a.tor: cannot be read (bad header)",
            ),
            (
                Notice::Incomplete {
                    archive: PathBuf::from("Assets/a.tor"),
                    short_by: 1024,
                },
                "Assets/a.tor: its file table points 1024 bytes past the end; finish the patch with OpenHero closed",
            ),
            (
                Notice::OverrideAmbiguous {
                    file: PathBuf::from("/mods/1234.dds"),
                    candidates: vec!["/a/b.dds".to_string(), "/a/c.dds".to_string()],
                },
                "/mods/1234.dds: matches 2 game files (/a/b.dds, /a/c.dds); move it into the folder of the one it replaces",
            ),
            (
                Notice::OverrideUnmatched {
                    file: PathBuf::from("/mods/what.txt"),
                },
                "/mods/what.txt: matches no known game file, so it is ignored",
            ),
            (
                Notice::PackageBroken {
                    dir: dir.clone(),
                    line: 0,
                    message: "no `id` line".to_string(),
                },
                "/mods/restyle: mod.txt: no `id` line",
            ),
            (
                Notice::PackageBroken {
                    dir: dir.clone(),
                    line: 3,
                    message: "not a mod line".to_string(),
                },
                "/mods/restyle: mod.txt, line 3: not a mod line",
            ),
            (
                Notice::PackageDuplicateId {
                    id: "restyle".to_string(),
                    dirs: vec![PathBuf::from("/mods/a"), PathBuf::from("/mods/b")],
                },
                "restyle: 2 folders claim this id (/mods/a, /mods/b); the first by folder name loads",
            ),
            (
                Notice::PackageMissingRequires {
                    id: "restyle".to_string(),
                    missing: vec!["base".to_string(), "ui".to_string()],
                },
                "restyle: needs base, ui, which is not present; left out",
            ),
            (
                Notice::PackageOrderCycle {
                    ids: vec!["a".to_string(), "b".to_string()],
                },
                "a, b: `after` edges form a circle, so these are ordered by id",
            ),
            (
                Notice::PackageCosmeticButSim {
                    id: "restyle".to_string(),
                },
                "restyle: cosmetic, but carries records/ or data/ that the sim reads",
            ),
            (
                Notice::PackageIdMismatch {
                    dir: dir.clone(),
                    id: "other".to_string(),
                    folder: "restyle".to_string(),
                },
                "/mods/restyle: mod id other does not match its folder name restyle",
            ),
            (
                Notice::OverlayBroken {
                    file: overlay.clone(),
                    line: 2,
                    message: "not an overlay line".to_string(),
                },
                "/mods/restyle/records/x.txt: line 2: not an overlay line; the line is skipped",
            ),
            (
                Notice::OverlayUnguarded {
                    file: overlay.clone(),
                },
                "/mods/restyle/records/x.txt: no `check` line, so it follows a patch blindly",
            ),
            (
                Notice::LookMissing {
                    file: overlay.clone(),
                    line: 2,
                    look: "gone.txt".to_string(),
                },
                "/mods/restyle/records/x.txt: line 2: looks/gone.txt is not in its package; the record keeps its own look",
            ),
            (
                Notice::LookUnreadable {
                    file: overlay.clone(),
                    line: 2,
                    look: "bad.txt".to_string(),
                    message: "stream did not contain valid UTF-8".to_string(),
                },
                "/mods/restyle/records/x.txt: line 2: looks/bad.txt cannot be read (stream did not contain valid UTF-8); nothing is worn",
            ),
        ];
        for (notice, expected) in cases {
            assert_eq!(notice.describe(), expected);
            assert!(
                !notice.describe().contains('{'),
                "a mod author never sees a Rust field: {}",
                notice.describe()
            );
        }
    }

    #[test]
    fn located_struct_is_compacted_and_read_hash_magic_works() {
        assert!(
            std::mem::size_of::<Located>() < 48,
            "Located should be smaller than 48 bytes, got {}",
            std::mem::size_of::<Located>()
        );
        let root = tempdir::Dir::new();
        let assets = root.0.join("Assets");
        std::fs::create_dir_all(&assets).unwrap();
        let h = hash::game_path_hash("/sound/test.bnk");
        let archive_bytes = myp::build(&[(h, b"BKHD\x01\x02\x03\x04", false)]);
        std::fs::write(assets.join("swtor_main_bnk_audio_1.tor"), archive_bytes).unwrap();
        let inst = Install::open(&root.0).unwrap();
        assert_eq!(inst.read_hash_magic(h), Some(*b"BKHD"));
        // Second call hits the kinds cache.
        assert_eq!(inst.read_hash_magic(h), Some(*b"BKHD"));
    }

    #[test]
    fn load_names_parses_hash_dict_and_bare_paths_without_comments() {
        let root = tempdir::Dir::new();
        std::fs::create_dir_all(root.0.join("Assets")).unwrap();
        let mut inst = Install::open(&root.0).unwrap();
        let dict = "\n# comment line\nonly_two#parts\n00000001#00000002#/resources/a.gr2#deadbeef\n/resources/b.dds\n";
        assert_eq!(inst.load_names(dict), 2);
        assert_eq!(
            inst.name(hash::file_hash("/resources/a.gr2")),
            Some("/resources/a.gr2")
        );
        assert_eq!(
            inst.name(hash::file_hash("/resources/b.dds")),
            Some("/resources/b.dds")
        );
    }

    /// A temporary folder without a dependency.
    pub(crate) mod tempdir {
        pub struct Dir(pub std::path::PathBuf);
        impl Dir {
            pub fn new() -> Self {
                use std::sync::atomic::{AtomicU32, Ordering};
                static N: AtomicU32 = AtomicU32::new(0);
                let p = std::env::temp_dir().join(format!(
                    "tor_vfs_test_{}_{}",
                    std::process::id(),
                    N.fetch_add(1, Ordering::Relaxed)
                ));
                std::fs::create_dir_all(&p).unwrap();
                Dir(p)
            }
        }
        impl Drop for Dir {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
    }
}
