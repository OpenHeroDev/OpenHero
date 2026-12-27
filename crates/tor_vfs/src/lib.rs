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
//! - **Override folder for addons** (as KOTOR's `Override`): a loose file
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
pub mod profile;
pub mod smm_zip;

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
    /// A manifest this reader cannot make sense of: a bad line, or no `id`.
    /// That package is left out, and the others still load.
    PackageBroken {
        dir: PathBuf,
        /// The manifest's file name: `addon.txt`, or the older `mod.txt`.
        file: String,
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
    /// A package needs one that is in the folder but not playing: turned off,
    /// or left out itself. It is left out too.
    PackageRequiresInactive {
        id: String,
        inactive: Vec<String>,
    },
    /// Two addons change the same things. The later in load order wins, and
    /// loose files (`_local`) win over every package. Often intended, so it
    /// is said and not failed on.
    PackageConflict {
        /// The game files, by name (by hash when no name is known), and the
        /// record fields, as `<record> <path>`.
        targets: Vec<String>,
        winner: String,
        loser: String,
    },
    /// A line of the profile that says which addons are on cannot be read.
    /// The other lines still count.
    ProfileBroken {
        file: PathBuf,
        /// 1-based line, or 0 when the whole file is at fault.
        line: usize,
        message: String,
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
    /// noticed rather than silently splitting one addon into two.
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
    /// away from its addon id, two addons that change the same thing, and an
    /// overlay that is honest about having no guard, are said and not failed on: `tor check` prints them as notes
    /// and exits 0.
    pub fn is_warning(&self) -> bool {
        !matches!(
            self,
            Notice::PackageIdMismatch { .. }
                | Notice::PackageConflict { .. }
                | Notice::OverlayUnguarded { .. }
        )
    }

    /// The notice as one line of prose, for `tor check` to print. It is read
    /// by an addon author, not by this crate's tests, so nothing here shows a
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
                file,
                line: 0,
                message,
            } => format!("{}: {file}: {message}", dir.display()),
            Notice::PackageBroken {
                dir,
                file,
                line,
                message,
            } => format!("{}: {file}, line {line}: {message}", dir.display()),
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
            Notice::PackageRequiresInactive { id, inactive } => format!(
                "{id}: needs {}, which is turned off or left out; left out too",
                inactive.join(", ")
            ),
            Notice::PackageConflict {
                targets,
                winner,
                loser,
            } => {
                const SHOWN: usize = 3;
                let mut what = targets
                    .iter()
                    .take(SHOWN)
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(", ");
                if targets.len() > SHOWN {
                    what += &format!(" and {} more", targets.len() - SHOWN);
                }
                format!("{winner} wins over {loser}: both change {what}")
            }
            Notice::ProfileBroken {
                file,
                line: 0,
                message,
            } => format!("{}: {message}", file.display()),
            Notice::ProfileBroken {
                file,
                line,
                message,
            } => format!(
                "{}: line {line}: {message}; the line is skipped",
                file.display()
            ),
            Notice::PackageOrderCycle { ids } => format!(
                "{}: `after` edges form a circle, so these are ordered by id",
                ids.join(", ")
            ),
            Notice::PackageCosmeticButSim { id } => {
                format!("{id}: cosmetic, but carries records/ or data/ that the sim reads")
            }
            Notice::PackageIdMismatch { dir, id, folder } => format!(
                "{}: addon id {id} does not match its folder name {folder}",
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

/// What changed in `Install` overrides after a toggle or rescan.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReloadDiff {
    pub changed_hashes: Vec<u64>,
    pub affects_characters: bool,
    pub affects_world_textures: bool,
    pub affects_world_models: bool,
    pub affects_fx: bool,
}

impl ReloadDiff {
    pub fn is_empty(&self) -> bool {
        self.changed_hashes.is_empty()
    }
}

#[derive(Debug, Default)]
struct OverrideState {
    override_dir: Option<PathBuf>,
    overrides: HashMap<u64, overrides::Loose>,
    override_notices: Vec<Notice>,
    profile_path: Option<PathBuf>,
    profile: profile::Profile,
    packages: Vec<package::Package>,
    packages_off: Vec<package::Package>,
    local_overrides: Option<u64>,
    overlays: Vec<overlay::Layer>,
    look_files: Vec<(PathBuf, Vec<overlay::LookFile>)>,
}

pub struct Install {
    pub root: PathBuf,
    pub archives: Vec<Archive>,
    pub notices: Vec<Notice>,
    index: hash::U64Map<Located>,
    names: hash::U64Map<Box<str>>,
    /// Mutable override/addon state behind an `RwLock` so `Arc<Install>` can reload live.
    state: std::sync::RwLock<OverrideState>,
    /// Serializes concurrent override rescans and addon toggles so disk I/O runs
    /// without holding `state`'s write lock while preventing out-of-order swaps.
    rescan_lock: std::sync::Mutex<()>,
    /// What each file starts with, so a sweep over every entry does not
    /// open them all. Saved when the install is dropped.
    kinds: std::sync::Mutex<cache::Kinds>,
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
            state: std::sync::RwLock::new(OverrideState {
                override_dir: overrides::default_dir(),
                profile_path: profile::default_path(),
                ..Default::default()
            }),
            rescan_lock: std::sync::Mutex::new(()),
            kinds: std::sync::Mutex::new(cache::Kinds::lazy(root)),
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

    pub fn override_dir(&self) -> Option<PathBuf> {
        self.state.read().unwrap().override_dir.clone()
    }

    /// Uses `dir` as the addon folder (or none), and scans it.
    pub fn set_override_dir(&self, dir: Option<PathBuf>) {
        let _guard = self.rescan_lock.lock().unwrap_or_else(|e| e.into_inner());
        self.state.write().unwrap().override_dir = dir;
        self.rescan_overrides_serialized();
    }

    /// Uses the file at `path` to say which addons are on (or none: all are),
    /// and scans the folder with it.
    pub fn set_profile_path(&self, path: Option<PathBuf>) {
        let _guard = self.rescan_lock.lock().unwrap_or_else(|e| e.into_inner());
        self.state.write().unwrap().profile_path = path;
        self.rescan_overrides_serialized();
    }

    /// Turns the addon `id` on or off, saves the choice, and scans the folder
    /// with it. When it cannot be saved, nothing changes.
    pub fn set_addon_on(&self, id: &str, on: bool) -> std::io::Result<ReloadDiff> {
        let _guard = self.rescan_lock.lock().unwrap_or_else(|e| e.into_inner());
        let (mut chosen, profile_path, override_dir) = {
            let st = self.state.read().unwrap();
            (
                st.profile.clone(),
                st.profile_path.clone(),
                st.override_dir.clone(),
            )
        };
        chosen.set(id, on);
        if let Some(path) = &profile_path {
            chosen.save(path)?;
        }
        Ok(self.rescan_with_inputs(override_dir, profile_path, Some(chosen)))
    }

    /// Reads the addon folder again: after a player adds or removes addons, or
    /// after loading names (flat files are matched by name). Cheap enough
    /// to call whenever the folder changes.
    pub fn rescan_overrides(&self) -> ReloadDiff {
        let _guard = self.rescan_lock.lock().unwrap_or_else(|e| e.into_inner());
        self.rescan_overrides_serialized()
    }

    fn rescan_overrides_serialized(&self) -> ReloadDiff {
        let (override_dir, profile_path) = {
            let st = self.state.read().unwrap();
            (st.override_dir.clone(), st.profile_path.clone())
        };
        self.rescan_with_inputs(override_dir, profile_path, None)
    }

    fn classify_diff(
        &self,
        changed: &[u64],
        old_map: &HashMap<u64, overrides::Loose>,
        new_map: &HashMap<u64, overrides::Loose>,
    ) -> ReloadDiff {
        let mut diff = ReloadDiff {
            changed_hashes: changed.to_vec(),
            ..Default::default()
        };
        for &h in changed {
            let name = self.names.get(&h).map(|s| s.to_ascii_lowercase());
            let ext = name
                .as_deref()
                .and_then(|n| n.rsplit_once('.').map(|(_, e)| e.to_string()))
                .or_else(|| {
                    new_map
                        .get(&h)
                        .or_else(|| old_map.get(&h))
                        .and_then(|l| l.extension_lower())
                });
            let ext_s = ext.as_deref().unwrap_or("");
            let is_fx = matches!(ext_s, "fxspec" | "prt" | "clo" | "rul")
                || name
                    .as_deref()
                    .is_some_and(|n| n.contains("/art/fx/") || n.contains("/fx/"));
            if is_fx {
                diff.affects_fx = true;
                continue;
            }
            let is_dynamic = name
                .as_deref()
                .is_some_and(|n| n.contains("/art/dynamic/") || n.contains("/character/"));
            if is_dynamic {
                diff.affects_characters = true;
                continue;
            }
            if name.as_deref().is_some_and(|n| n.contains("/art/shaders/")) {
                diff.affects_characters = true;
                diff.affects_world_textures = true;
                continue;
            }
            let is_static_world = name
                .as_deref()
                .is_some_and(|n| n.contains("/art/static/") || n.contains("/world/"));
            if ext_s == "gr2" {
                if is_static_world {
                    diff.affects_world_models = true;
                } else if name.is_none() {
                    diff.affects_characters = true;
                    diff.affects_world_models = true;
                } else {
                    diff.affects_world_models = true;
                }
            } else if matches!(ext_s, "dds" | "tex" | "mat" | "xml") {
                if is_static_world {
                    diff.affects_world_textures = true;
                } else if name.is_none() {
                    diff.affects_characters = true;
                    diff.affects_world_textures = true;
                } else {
                    diff.affects_world_textures = true;
                }
            }
        }
        diff
    }

    /// Runs all disk, zip, override, and overlay scanning without holding
    /// `self.state`'s lock, acquiring the write lock only to compute the diff
    /// and swap in the new [`OverrideState`].
    fn rescan_with_inputs(
        &self,
        override_dir: Option<PathBuf>,
        profile_path: Option<PathBuf>,
        updated_profile: Option<profile::Profile>,
    ) -> ReloadDiff {
        let mut profile_notices = vec![];
        let profile = if let Some(path) = &profile_path {
            let (loaded, problems) = profile::Profile::load(path);
            profile_notices.extend(problems.into_iter().map(|p| Notice::ProfileBroken {
                file: path.clone(),
                line: p.line,
                message: p.message,
            }));
            loaded
        } else {
            updated_profile.unwrap_or_else(|| self.state.read().unwrap().profile.clone())
        };
        let (scanned, found) = match &override_dir {
            Some(d) => {
                let found = package::scan(d, &profile);
                (overrides::scan(d, &self.names, &found.packages), found)
            }
            None => Default::default(),
        };
        let package::Scan {
            mut packages,
            off,
            notices: package_notices,
        } = found;
        let overrides::Scan {
            files,
            local,
            mut notices,
            packages: file_rows,
        } = scanned;
        notices.extend(profile_notices);
        notices.extend(package_notices);
        // Each package read once: its `files/` rows and its `records/*.txt`
        // fold into the number co-op compares, and its overlays are what
        // `tor check` reports. An overlay-only addon is an addon like any other.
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
            let layers = found.files.into_iter().filter_map(|parsed| parsed.layer);
            overlays.extend(layers.map(|layer| (p.id().to_string(), layer)));
        }
        notices.extend(overrides::conflicts(
            overlay::overlaps(&overlays).into_iter(),
        ));
        let overlays = overlays.into_iter().map(|(_, layer)| layer).collect();

        let mut st = self.state.write().unwrap();
        let mut changed: Vec<u64> = Vec::new();
        for (h, new_l) in &files {
            if st.overrides.get(h) != Some(new_l) {
                changed.push(*h);
            }
        }
        for h in st.overrides.keys() {
            if !files.contains_key(h) {
                changed.push(*h);
            }
        }
        changed.sort_unstable();
        let diff = self.classify_diff(&changed, &st.overrides, &files);

        st.profile = profile;
        st.overrides = files;
        st.local_overrides = local;
        st.packages = packages;
        st.packages_off = off;
        st.overlays = overlays;
        st.look_files = look_files;
        st.override_notices = notices;
        diff
    }

    /// Every file the addon folder replaces or adds: (hash, the loose file).
    pub fn overridden(&self) -> Vec<(u64, overrides::Loose)> {
        self.state
            .read()
            .unwrap()
            .overrides
            .iter()
            .map(|(h, l)| (*h, l.clone()))
            .collect()
    }

    /// The addon folder's packages that are on, in load order
    /// (`package::scan`).
    pub fn packages(&self) -> Vec<package::Package> {
        self.state.read().unwrap().packages.clone()
    }

    /// The addon folder's packages the player has turned off. Nothing of
    /// theirs is used.
    pub fn packages_off(&self) -> Vec<package::Package> {
        self.state.read().unwrap().packages_off.clone()
    }

    /// Counts of `(enabled, disabled)` packages without cloning any [`package::Package`].
    pub fn package_counts(&self) -> (usize, usize) {
        let st = self.state.read().unwrap();
        (st.packages.len(), st.packages_off.len())
    }

    /// Root directories of enabled packages in load order without cloning
    /// zip asset lists or manifests.
    pub fn package_dirs(&self) -> Vec<PathBuf> {
        let st = self.state.read().unwrap();
        st.packages.iter().map(|p| p.dir.clone()).collect()
    }

    /// Borrows the enabled and disabled package slices under a brief read lock
    /// so callers can inspect metadata without deep-cloning `Vec<Package>`.
    pub fn visit_packages<R>(
        &self,
        f: impl FnOnce(&[package::Package], &[package::Package]) -> R,
    ) -> R {
        let st = self.state.read().unwrap();
        f(&st.packages, &st.packages_off)
    }

    /// The `records/*.txt` layers, in package load order.
    pub fn overlays(&self) -> Vec<overlay::Layer> {
        self.state.read().unwrap().overlays.clone()
    }

    /// Each package's `looks/*.txt` under the folder they were read from, in
    /// package load order.
    pub fn looks(&self) -> Vec<(PathBuf, Vec<overlay::LookFile>)> {
        self.state.read().unwrap().look_files.clone()
    }

    /// Current override/addon notices from the latest scan.
    pub fn override_notices(&self) -> Vec<Notice> {
        self.state.read().unwrap().override_notices.clone()
    }

    /// Archive notices plus current override/addon notices.
    pub fn all_notices(&self) -> Vec<Notice> {
        let mut out = self.notices.clone();
        out.extend(self.state.read().unwrap().override_notices.iter().cloned());
        out
    }

    /// Each addon and what it changes: packages in load order, then `_local`
    /// for loose files at the folder's own root.
    pub fn addons(&self) -> Vec<(String, u64)> {
        let st = self.state.read().unwrap();
        let mut out: Vec<(String, u64)> = st
            .packages
            .iter()
            .map(|p| (p.id().to_string(), p.fingerprint))
            .collect();
        if let Some(fp) = st.local_overrides {
            out.push((overrides::LOCAL.to_string(), fp));
        }
        out
    }

    /// What a hash holds, from the addon folder if an addon replaces it. Key
    /// caches by this, so removing an addon brings the original back.
    pub fn content_key(&self, h: u64) -> Option<ContentKey> {
        if let Some(o) = self.state.read().unwrap().overrides.get(&h) {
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
                // Lines from when addons were called mods.
                .map(|(a, b)| match a.strip_prefix("mod.") {
                    Some(id) => (format!("addon.{id}"), b.to_string()),
                    None => (a.to_string(), b.to_string()),
                })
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

    /// One line per archive (and one for the addon folder, if it holds
    /// anything): name, tab, fingerprint. Save it after a run.
    pub fn manifest(&self) -> String {
        let mut out: String = self
            .archives
            .iter()
            .map(|a| format!("{}\t{}\n", a.name, fingerprint_text(&a.fingerprint)))
            .collect();
        // Addons change what the game reads too: co-op peers and caches must see it.
        {
            let st = self.state.read().unwrap();
            if !st.overrides.is_empty() {
                out += &format!("override\t{:016x}\n", overrides::fingerprint(&st.overrides));
            }
        }
        // One line per addon, so a peer (or a saved run) can name what differs
        // and an added or removed addon is a change like any other.
        for (id, fp) in self.addons() {
            out += &format!("addon.{id}\t{fp:016x}\n");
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

    /// Files in the game's archives (addons that only add files not counted).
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

    /// A file's contents: the addon folder's copy if there is one, else the
    /// archives', read in place.
    pub fn read_hash(&self, h: u64) -> Option<Result<Cow<'_, [u8]>, myp::Error>> {
        let ov = self.state.read().unwrap().overrides.get(&h).cloned();
        if let Some(o) = ov {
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
    /// The first `n` bytes of a file by hash (the addon folder's copy first).
    ///
    /// A sweep only wants to know what a file starts with. Those four bytes
    /// are remembered, so the second sweep over 800,000 entries reads the
    /// handful that match and none of the rest.
    pub fn read_hash_prefix(&self, h: u64, n: usize) -> Option<Result<Cow<'_, [u8]>, myp::Error>> {
        let has_override = self.state.read().unwrap().overrides.contains_key(&h);
        if n <= 4
            && let Some(l) = self.index.get(&h)
            && !has_override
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
        let ov = self.state.read().unwrap().overrides.get(&h).cloned();
        if let Some(o) = ov {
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
        let ov = self.state.read().unwrap().overrides.get(&h).cloned();
        if let Some(o) = ov {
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
        let ov = self.state.read().unwrap().overrides.get(&h).cloned();
        if let Some(o) = ov {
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
        if !self.state.read().unwrap().overrides.is_empty() {
            return None;
        }
        cache::load_clip_names(&self.root, self.clip_names_stamp())
    }

    /// Saves the `game_clip_names` list for future launches unless overrides are active.
    pub fn save_clip_names_cache(&self, text: &str) {
        if !self.state.read().unwrap().overrides.is_empty() {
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
        let tor = dir.0.join("Assets/main_test_1.tor");
        std::fs::write(&tor, myp::build(&built)).unwrap();
        // The same time for all, so that only their contents tell two apart.
        let time = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);
        let file = std::fs::File::options().write(true).open(&tor).unwrap();
        file.set_modified(time).unwrap();
        drop(file);
        let i = Install::open(&dir.0).unwrap();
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
        assert!(i.all_notices().iter().any(
            |n| matches!(n, Notice::OverrideAmbiguous { candidates, .. } if candidates.len() == 2)
        ));
        assert!(i.all_notices().iter().any(
            |n| matches!(n, Notice::OverrideUnmatched { file } if file.ends_with("nothing.txt"))
        ));
        assert!(
            i.changes_since(&before)
                .contains(&"added override".to_string())
        );
        let modded = i.content_key(hash::file_hash("/resources/art/a.dds"));
        // Removing the addon brings the original back, with its own cache key.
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
        let (d, i) = install(&[("/resources/art/a.dds", b"original", false)]);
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
        assert!(i.all_notices().is_empty(), "{:?}", i.all_notices());
        // A broken manifest is a notice, and fixing it clears it on rescan.
        std::fs::write(ov.join("tuning/mod.txt"), b"id Tuning speed fast\n").unwrap();
        i.rescan_overrides();
        assert!(i.packages().is_empty());
        assert!(
            i.all_notices()
                .iter()
                .any(|n| matches!(n, Notice::PackageBroken { message, .. } if message.contains("start with a lower-case"))),
            "{:?}",
            i.all_notices()
        );
        std::fs::write(ov.join("tuning/mod.txt"), b"id tuning\n").unwrap();
        i.rescan_overrides();
        assert_eq!(i.packages().len(), 1);
        assert!(i.all_notices().is_empty(), "{:?}", i.all_notices());
    }

    #[test]
    fn an_addon_turned_off_changes_nothing_and_comes_back() {
        let (d, i) = install(&[
            ("/resources/a.dds", b"original a", false),
            ("/resources/b.dds", b"original b", false),
        ]);
        let ov = d.0.join("override");
        for (id, file, data) in [
            ("one", "a.dds", b"addon one"),
            ("two", "b.dds", b"addon two"),
        ] {
            let files = ov.join(id).join("files/resources");
            std::fs::create_dir_all(&files).unwrap();
            std::fs::write(files.join(file), data).unwrap();
            std::fs::write(ov.join(id).join("addon.txt"), format!("id {id}\n")).unwrap();
        }
        let one = ov.join("one");
        for (dir, text) in [
            ("records", "record abl.one\nlook face.txt\nbad line\n"),
            ("looks", "body bfn\n"),
        ] {
            std::fs::create_dir_all(one.join(dir)).unwrap();
            std::fs::write(one.join(dir).join("face.txt"), text).unwrap();
        }
        let profile = d.0.join("settings/addons/default.txt");
        i.set_profile_path(Some(profile.clone()));
        let stock = (i.manifest(), i.all_notices().len());
        i.set_override_dir(Some(ov.clone()));
        let read = |i: &Install, p: &str| i.read(p).unwrap().unwrap().into_owned();
        let ids = |i: &Install| -> Vec<String> {
            i.addons().iter().map(|(id, _)| id.to_string()).collect()
        };
        assert!(!profile.exists(), "looking saves nothing");
        assert_eq!(ids(&i), ["one", "two"], "no profile: every addon is on");
        assert_eq!((i.overlays().len(), i.looks().len()), (1, 1));
        let all_on = i.manifest();

        i.set_addon_on("one", false).unwrap();
        assert_eq!(read(&i, "/resources/a.dds"), b"original a");
        assert_eq!(read(&i, "/resources/b.dds"), b"addon two");
        assert_eq!(ids(&i), ["two"], "co-op peers don't see it either");
        assert_eq!(i.packages_off()[0].id(), "one");
        assert_eq!((i.overlays().len(), i.looks().len()), (0, 0));
        assert!(i.all_notices().is_empty(), "{:?}", i.all_notices());

        i.set_addon_on("two", false).unwrap();
        assert_eq!(
            (i.manifest(), i.all_notices().len()),
            stock,
            "the game's own again"
        );

        // A restart: the choice is read back from the file.
        let again = Install::open(&d.0).unwrap();
        again.set_override_dir(Some(ov));
        again.set_profile_path(Some(profile));
        assert!(ids(&again).is_empty());
        again.set_addon_on("one", true).unwrap();
        again.set_addon_on("two", true).unwrap();
        assert_eq!(again.manifest(), all_on);
        assert_eq!(read(&again, "/resources/a.dds"), b"addon one");
    }

    #[test]
    fn addons_that_change_the_same_thing_are_reported_with_the_winner() {
        const NAME: &str = "/resources/a.dds";
        let (d, mut i) = install(&[(NAME, b"original", false)]);
        let ov = d.0.join("override");
        // By folder name `aaa` comes first; it asks to load after `zzz`.
        for (id, manifest) in [("aaa", "id aaa\nafter zzz\n"), ("zzz", "id zzz\n")] {
            let files = ov.join(id).join("files/resources");
            std::fs::create_dir_all(&files).unwrap();
            std::fs::create_dir_all(ov.join(id).join("records")).unwrap();
            std::fs::write(files.join("a.dds"), id).unwrap();
            std::fs::write(
                ov.join(id).join("records/x.txt"),
                "record abl.one\ncheck rank 1\nset cooldown 9\nadd rank 2\n",
            )
            .unwrap();
            std::fs::write(
                ov.join(id).join("addon.txt"),
                format!("{manifest}affects sim\n"),
            )
            .unwrap();
        }
        i.set_profile_path(None);
        i.set_override_dir(Some(ov.clone()));
        i.load_names(NAME);
        let read = |i: &Install| i.read(NAME).unwrap().unwrap().into_owned();
        let said =
            |i: &Install| -> Vec<String> { i.all_notices().iter().map(Notice::describe).collect() };
        assert_eq!(read(&i), b"aaa", "the later in load order wins");
        assert_eq!(
            said(&i),
            [
                "aaa wins over zzz: both change /resources/a.dds",
                "aaa wins over zzz: both change abl.one cooldown",
            ]
        );
        assert!(!i.all_notices().iter().any(Notice::is_warning));

        // A loose file is the last word over both.
        std::fs::create_dir_all(ov.join("resources")).unwrap();
        std::fs::write(ov.join("resources/a.dds"), "by hand").unwrap();
        i.rescan_overrides();
        assert_eq!(read(&i), b"by hand");
        assert_eq!(
            said(&i)[..2],
            [
                "_local wins over aaa: both change /resources/a.dds",
                "_local wins over zzz: both change /resources/a.dds",
            ]
        );

        // With one turned off there is nothing to disagree about.
        std::fs::remove_file(ov.join("resources/a.dds")).unwrap();
        i.set_addon_on("aaa", false).unwrap();
        assert_eq!(read(&i), b"zzz");
        assert!(said(&i).is_empty(), "{:?}", said(&i));
    }

    #[test]
    fn an_addon_left_out_replaces_no_files() {
        let (d, i) = install(&[("/resources/a.dds", b"original", false)]);
        let ov = d.0.join("override");
        let files = ov.join("needy/files/resources");
        std::fs::create_dir_all(&files).unwrap();
        std::fs::write(files.join("a.dds"), b"modded").unwrap();
        std::fs::write(ov.join("needy/addon.txt"), "id needy\nrequires gone\n").unwrap();
        i.set_profile_path(None);
        i.set_override_dir(Some(ov));
        assert_eq!(
            i.read("/resources/a.dds").unwrap().unwrap().as_ref(),
            b"original"
        );
    }

    #[test]
    fn each_mod_has_its_own_fingerprint() {
        let (d, i) = install(&[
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
        let mods = i.addons();
        let ids: Vec<&str> = mods.iter().map(|(id, _)| id.as_str()).collect();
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
                .contains(&format!("addon.one\t{:016x}", i.packages()[0].fingerprint))
        );
        // Changing one addon changes that addon's number, and names it for co-op.
        package("one", "a.dds", b"mod a, second take");
        i.rescan_overrides();
        let after: Vec<(String, u64)> = i
            .addons()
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
        // The other addon still reads as its own file, untouched.
        let read = |i: &Install, p: &str| i.read(p).unwrap().unwrap().into_owned();
        assert_eq!(read(&i, "/resources/b.dds"), b"mod b");
        assert_eq!(read(&i, "/resources/a.dds"), b"mod a, second take");
    }

    #[test]
    fn an_overlay_only_mod_is_not_a_stock_game() {
        let (d, i) = install(&[("/resources/a.dds", b"a", false)]);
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
            i.addons()
                .iter()
                .map(|(id, fp)| (id.to_string(), *fp))
                .collect()
        };
        let before = mods(&i);
        assert_eq!(before.len(), 1);
        assert_eq!(before[0].0, "tuning");
        assert_ne!(before[0].1, 0, "a record edit is a mod like any other");
        // Editing the overlay is a different addon, and co-op names it.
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
        assert_eq!(i.addons()[0].1, 0);
    }

    #[test]
    fn a_packages_record_overlays_are_read_and_reported() {
        let (d, i) = install(&[("/resources/a.dds", b"a", false)]);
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
        let overlays = i.overlays();
        let records: Vec<&str> = overlays.iter().map(|l| l.record.as_str()).collect();
        assert_eq!(records, ["abl.one", "abl.two"], "by file name; .md ignored");
        assert_eq!(
            i.overlays()[0].ops.len(),
            0,
            "the unreadable line is skipped"
        );
        assert!(i.all_notices().iter().any(|n| matches!(
            n,
            Notice::OverlayBroken { line: 2, message, .. }
                if message.contains("not an overlay line") && n.is_warning()
        )));
        assert!(
            i.all_notices()
                .iter()
                .any(|n| matches!(n, Notice::OverlayUnguarded { file, .. }
                    if file.ends_with("broken.txt") && !n.is_warning())),
            "a guardless overlay is a note: {:?}",
            i.all_notices()
        );
        assert!(!i.all_notices().iter().any(
            |n| matches!(n, Notice::OverlayUnguarded { file, .. } if file.ends_with("guarded.txt"))
        ));
    }

    #[test]
    fn a_packages_looks_are_read_and_fingerprinted() {
        let (d, i) = install(&[]);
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
        let before = i.addons()[0].1;
        assert_ne!(before, 0, "a look-only mod is a mod like any other");
        // The look's text is what the package's number is keyed by.
        std::fs::write(p.join("looks/jaesadark.txt"), "body bfn\nslot head 2 -\n").unwrap();
        i.rescan_overrides();
        assert_ne!(i.addons()[0].1, before);
        assert_eq!(
            i.looks()[0].1[0].text.as_deref(),
            Ok("body bfn\nslot head 2 -\n")
        );
    }

    #[test]
    fn a_look_naming_a_missing_file_is_a_warning() {
        let (d, i) = install(&[]);
        let ov = d.0.join("override");
        let p = ov.join("restyle");
        std::fs::create_dir_all(p.join("records")).unwrap();
        std::fs::write(p.join("mod.txt"), "id restyle\n").unwrap();
        std::fs::write(p.join("records/x.txt"), "record npp.one\nlook gone.txt\n").unwrap();
        i.set_override_dir(Some(ov));
        assert!(
            i.all_notices().iter().any(|n| matches!(
                n,
                Notice::LookMissing { file, line: 2, look }
                    if look.as_str() == "gone.txt" && file.ends_with("x.txt")
            )),
            "{:?}",
            i.all_notices()
        );
        let all = i.all_notices();
        let found = all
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
            !i.all_notices()
                .iter()
                .any(|n| matches!(n, Notice::LookMissing { .. })),
            "{:?}",
            i.all_notices()
        );
    }

    #[test]
    fn a_look_whose_file_cannot_be_read_is_a_warning() {
        let (d, i) = install(&[]);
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
            i.all_notices().iter().any(|n| matches!(
                n,
                Notice::LookUnreadable { file, line: 2, look, message }
                    if look.as_str() == "bad.txt" && file.ends_with("x.txt") && !message.is_empty()
            )),
            "{:?}",
            i.all_notices()
        );
        assert!(
            !i.all_notices()
                .iter()
                .any(|n| matches!(n, Notice::LookMissing { .. })),
            "the file is there; it just cannot be read: {:?}",
            i.all_notices()
        );
        let all = i.all_notices();
        let found = all
            .iter()
            .find(|n| matches!(n, Notice::LookUnreadable { .. }))
            .unwrap();
        assert!(found.is_warning(), "an unreadable restyle is to be fixed");
    }

    #[test]
    fn a_renamed_folder_and_a_guardless_overlay_are_notes() {
        let (d, i) = install(&[]);
        let ov = d.0.join("override");
        let p = ov.join("the-folder");
        std::fs::create_dir_all(p.join("records")).unwrap();
        // `affects sim`: a cosmetic package carrying `records/` is a real
        // notice, which this test does not want mixed in.
        std::fs::write(p.join("mod.txt"), "id other-name\naffects sim\n").unwrap();
        std::fs::write(p.join("records/x.txt"), "record abl.one\nset cooldown 1\n").unwrap();
        i.set_override_dir(Some(ov));
        assert!(
            i.all_notices()
                .iter()
                .any(|n| matches!(n, Notice::PackageIdMismatch { .. })),
            "{:?}",
            i.all_notices()
        );
        assert!(
            !i.all_notices().iter().any(|n| n.is_warning()),
            "neither is a failure: {:?}",
            i.all_notices()
        );
        // A broken package still is.
        let bad = d.0.join("override/zz-bad");
        std::fs::create_dir_all(&bad).unwrap();
        std::fs::write(bad.join("mod.txt"), "no such key 1\n").unwrap();
        i.rescan_overrides();
        assert!(
            i.all_notices()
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
                    file: "addon.txt".to_string(),
                    line: 0,
                    message: "no `id` line".to_string(),
                },
                "/mods/restyle: addon.txt: no `id` line",
            ),
            (
                Notice::PackageRequiresInactive {
                    id: "needy".to_string(),
                    inactive: vec!["base".to_string()],
                },
                "needy: needs base, which is turned off or left out; left out too",
            ),
            (
                Notice::PackageConflict {
                    targets: ["/a", "/b", "/c", "/d", "/e"].map(String::from).to_vec(),
                    winner: "two".to_string(),
                    loser: "one".to_string(),
                },
                "two wins over one: both change /a, /b, /c and 2 more",
            ),
            (
                Notice::ProfileBroken {
                    file: PathBuf::from("/settings/addons/default.txt"),
                    line: 2,
                    message: "`maybe x` is not `on <id>` or `off <id>`".to_string(),
                },
                "/settings/addons/default.txt: line 2: `maybe x` is not `on <id>` or `off <id>`; the line is skipped",
            ),
            (
                Notice::PackageBroken {
                    dir: dir.clone(),
                    file: "mod.txt".to_string(),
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
                "/mods/restyle: addon id other does not match its folder name restyle",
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

    /// Minimal clean-room ZIP builder for tests (`(member_name, data, deflate)`).
    fn build_test_zip(entries: &[(&str, &[u8], bool)]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut cd = Vec::new();
        for (name, data, deflate) in entries {
            let local_offset = out.len() as u32;
            let method: u16 = if *deflate { 8 } else { 0 };
            let comp = if *deflate {
                miniz_oxide::deflate::compress_to_vec(data, 6)
            } else {
                data.to_vec()
            };
            // Simple CRC32 (IEEE 802.3)
            let mut crc = 0xFFFF_FFFFu32;
            for &b in *data {
                crc ^= u32::from(b);
                for _ in 0..8 {
                    let mask = (crc & 1).wrapping_neg();
                    crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
                }
            }
            crc = !crc;

            let name_bytes = name.as_bytes();
            let name_len = name_bytes.len() as u16;
            let comp_len = comp.len() as u32;
            let uncomp_len = data.len() as u32;

            // Local file header
            out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
            out.extend_from_slice(&20u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&method.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&crc.to_le_bytes());
            out.extend_from_slice(&comp_len.to_le_bytes());
            out.extend_from_slice(&uncomp_len.to_le_bytes());
            out.extend_from_slice(&name_len.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(name_bytes);
            out.extend_from_slice(&comp);

            // Central directory header
            cd.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
            cd.extend_from_slice(&20u16.to_le_bytes());
            cd.extend_from_slice(&20u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&method.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&crc.to_le_bytes());
            cd.extend_from_slice(&comp_len.to_le_bytes());
            cd.extend_from_slice(&uncomp_len.to_le_bytes());
            cd.extend_from_slice(&name_len.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u32.to_le_bytes());
            cd.extend_from_slice(&local_offset.to_le_bytes());
            cd.extend_from_slice(name_bytes);
        }
        let cd_offset = out.len() as u32;
        let cd_size = cd.len() as u32;
        let count = entries.len() as u16;
        out.extend_from_slice(&cd);
        // EOCD
        out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&count.to_le_bytes());
        out.extend_from_slice(&count.to_le_bytes());
        out.extend_from_slice(&cd_size.to_le_bytes());
        out.extend_from_slice(&cd_offset.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out
    }

    #[test]
    fn smm_zip_replace_fanout_and_live_toggle_revert() {
        let weapon_a = "/resources/art/dynamic/weapon/model/electroblade_a.gr2";
        let weapon_b = "/resources/art/dynamic/weapon/model/electroblade_b.gr2";
        let (d, mut i) = install(&[
            (weapon_a, b"vanilla_a", false),
            (weapon_b, b"vanilla_b", false),
        ]);
        i.load_names(&format!("{weapon_a}\n{weapon_b}\n"));

        let ov = d.0.join("override");
        std::fs::create_dir_all(&ov).unwrap();
        let settings = "\
#-----WEAPONS-----\r\n\
#Classic Vibroswords : Replaces electroblades with classic blades.\r\n\
replace /resources/art/dynamic/weapon/model/electroblade_a.gr2 SubFolder/cv_blade.gr2\r\n\
replace /resources/art/dynamic/weapon/model/electroblade_b.gr2 SubFolder/cv_blade.gr2\r\n";
        let zip_bytes = build_test_zip(&[
            ("SETTINGS.txt", settings.as_bytes(), true),
            ("SubFolder/cv_blade.gr2", b"modded_blade_mesh", true),
        ]);
        std::fs::write(ov.join("Classic Vibroswords.zip"), zip_bytes).unwrap();
        i.set_profile_path(Some(d.0.join("settings/addons/default.txt")));
        i.set_override_dir(Some(ov));

        let pkgs = i.packages();
        assert_eq!(pkgs.len(), 1);
        let p = &pkgs[0];
        assert_eq!(p.format, package::AddonFormat::SwtorModManagerZip);
        assert_eq!(p.id(), "classic-vibroswords");
        assert_eq!(p.manifest.name, "Classic Vibroswords");
        assert_eq!(p.description, "Replaces electroblades with classic blades.");
        assert!(p.live_reloadable);
        assert!(!p.requires_restart);
        assert_eq!(p.file_count, 2);
        assert_eq!(p.node_override_count, 0);

        let ha = hash::file_hash(weapon_a);
        let hb = hash::file_hash(weapon_b);
        assert_eq!(&*i.read_hash(ha).unwrap().unwrap(), b"modded_blade_mesh");
        assert_eq!(&*i.read_hash(hb).unwrap().unwrap(), b"modded_blade_mesh");
        assert_eq!(&*i.read_hash_prefix(ha, 6).unwrap().unwrap(), b"modded");
        let modded_key = i.content_key(ha);

        // Disable via Arc<Install>-compatible &self method and verify revert to vanilla.
        let arc_install = std::sync::Arc::new(i);
        let diff_off = arc_install
            .set_addon_on("classic-vibroswords", false)
            .unwrap();
        assert!(!diff_off.is_empty());
        assert!(diff_off.affects_characters);
        assert!(diff_off.changed_hashes.contains(&ha));
        assert!(diff_off.changed_hashes.contains(&hb));
        assert_eq!(&*arc_install.read_hash(ha).unwrap().unwrap(), b"vanilla_a");
        assert_eq!(&*arc_install.read_hash(hb).unwrap().unwrap(), b"vanilla_b");
        assert_ne!(arc_install.content_key(ha), modded_key);

        // Re-enable and verify modded bytes return.
        let diff_on = arc_install
            .set_addon_on("classic-vibroswords", true)
            .unwrap();
        assert!(!diff_on.is_empty());
        assert_eq!(
            &*arc_install.read_hash(ha).unwrap().unwrap(),
            b"modded_blade_mesh"
        );
    }

    #[test]
    fn smm_zip_replacenode_and_raw_asset_variants() {
        let head_gr2 = "/resources/art/dynamic/head/model/head_bfn_lana_a01.gr2";
        let fx_tex = "/resources/art/fx/textures/bolt.dds";
        let (d, mut i) = install(&[
            (head_gr2, b"vanilla_head", false),
            (fx_tex, b"vanilla_fx", false),
        ]);
        i.load_names(&format!("{head_gr2}\n{fx_tex}\n"));

        let ov = d.0.join("override");
        std::fs::create_dir_all(&ov).unwrap();

        // Variant 2: replacenode in wrapper directory
        let node_settings = "\
#Jedi Robes Complete\n\
replacenode ipp.example.robe nodes/robe.node\n\
replace /resources/art/fx/textures/bolt.dds textures/bolt.dds\n";
        let node_zip = build_test_zip(&[
            ("JediRobes/settings.txt", node_settings.as_bytes(), false),
            ("JediRobes/nodes/robe.node", b"\x01\x02\x03\x04", false),
            ("JediRobes/textures/bolt.dds", b"modded_fx_dds", false),
        ]);
        std::fs::write(ov.join("Jedi Robes Complete.zip"), node_zip).unwrap();

        // Variant 3: raw asset zip with no settings.txt (stored + deflated)
        let raw_zip = build_test_zip(&[(
            "Alana/Companion/Lana/ClassicHead/head_bfn_lana_a01.gr2",
            b"lana_classic_head_mesh",
            true,
        )]);
        std::fs::write(ov.join("Lana Classic Head.zip"), raw_zip).unwrap();

        i.set_override_dir(Some(ov));
        let pkgs = i.packages();
        assert_eq!(pkgs.len(), 2);

        let robes = pkgs
            .iter()
            .find(|p| p.id() == "jedi-robes-complete")
            .unwrap();
        assert!(!robes.live_reloadable);
        assert!(robes.requires_restart);
        assert_eq!(robes.node_override_count, 1);

        let lana = pkgs.iter().find(|p| p.id() == "lana-classic-head").unwrap();
        assert!(lana.live_reloadable);
        assert!(!lana.requires_restart);
        assert_eq!(lana.node_override_count, 0);

        assert_eq!(
            &*i.read_hash(hash::file_hash(head_gr2)).unwrap().unwrap(),
            b"lana_classic_head_mesh"
        );
        assert_eq!(
            &*i.read_hash(hash::file_hash(fx_tex)).unwrap().unwrap(),
            b"modded_fx_dds"
        );
    }

    #[test]
    fn smm_zip_rejects_path_traversal_and_classifies_openhero_packages() {
        let d = tempdir::Dir::new();
        let bad_zip = build_test_zip(&[("../../evil.dds", b"bad", false)]);
        let bad_path = d.0.join("bad.zip");
        std::fs::write(&bad_path, bad_zip).unwrap();
        assert!(smm_zip::scan_zip(&bad_path).is_err());

        let ov = d.0.join("override");
        // Live-reloadable OpenHero package (only .dds/.gr2 under files/)
        let live = ov.join("hd-armor");
        std::fs::create_dir_all(live.join("files/resources/art")).unwrap();
        std::fs::write(live.join("addon.txt"), "id hd-armor\nname HD Armor\n").unwrap();
        std::fs::write(live.join("files/resources/art/a.dds"), b"dds").unwrap();

        // Restart-required OpenHero package (has .wem audio)
        let audio = ov.join("saber-audio");
        std::fs::create_dir_all(audio.join("files/resources/bnk")).unwrap();
        std::fs::write(
            audio.join("addon.txt"),
            "id saber-audio\nname Saber Audio\n",
        )
        .unwrap();
        std::fs::write(audio.join("files/resources/bnk/hit.wem"), b"wem").unwrap();

        let found = package::scan(&ov, &profile::Profile::default());
        let p_live = found
            .packages
            .iter()
            .find(|p| p.id() == "hd-armor")
            .unwrap();
        assert!(p_live.live_reloadable);
        assert!(!p_live.requires_restart);

        let p_audio = found
            .packages
            .iter()
            .find(|p| p.id() == "saber-audio")
            .unwrap();
        assert!(!p_audio.live_reloadable);
        assert!(p_audio.requires_restart);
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
