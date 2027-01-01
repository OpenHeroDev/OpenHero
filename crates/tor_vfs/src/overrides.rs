//! The addon folder, after KOTOR's `Override`: loose files that replace the
//! game's own. Three ways to name what a file replaces, tried in order:
//!
//! 1. **By hash:** a file named by the 16 hex digits of a name hash, with
//!    any extension (`0123456789abcdef.dds`). For files the hash
//!    dictionary can't name yet, and it survives renames between patches.
//! 2. **Nested:** a file at the same path as in the archives
//!    (`override/resources/art/.../x.dds` replaces `/resources/art/.../x.dds`).
//!    Always exact. A nested path the game doesn't have is added as a new file.
//! 3. **Flat, KOTOR style:** a file directly in the folder replaces the
//!    game file of the same name (`override/x.dds`), when exactly one known
//!    name ends that way; otherwise it is reported and ignored. Flat
//!    matching needs a loaded hash dictionary.
//!
//! A folder in there with an `addon.txt` is a package (`package`): only its
//! `files/` holds replacements, and each package's files are folded into a
//! number of their own, so co-op can name the addon that differs. Packages
//! apply in load order and loose files last, so the last one to replace a
//! file wins; one that is off or left out replaces nothing.
//!
//! A bare `records/` or `looks/` at the folder's own root is a package's
//! business, not the game's: those folders are skipped there, so an addon
//! missing its manifest does not add a made-up game file.
//!
//! The folder belongs to OpenHero, not to the game: `OPENHERO_OVERRIDE`,
//! else the platform's data folder (`%APPDATA%\OpenHero\override`,
//! `~/Library/Application Support/OpenHero/override`,
//! `~/.local/share/OpenHero/override`). Files are read from disk when
//! asked for; nothing is copied.

use crate::package::{AddonFormat, Package};
use crate::smm_zip::{ZipAssetTarget, ZipEntryMeta};
use crate::{Notice, hash};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// Where an override file's bytes come from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OverrideSource {
    File(PathBuf),
    ZipEntry {
        zip_path: PathBuf,
        member: String,
        local_header_offset: u64,
        compressed_size: u64,
        uncompressed_size: u64,
        crc32: u32,
        method: u16,
    },
}

/// One loose file or zip entry standing in for a game file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Loose {
    pub source: OverrideSource,
    pub size: u32,
    /// FNV-1a of the contents (or CRC32 for zip entries), so caches and co-op peers see a changed addon.
    pub checksum: u32,
}

/// One WEM sound override: either a replacement `.wem` file or a swap to another in-game WEM ID.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WemOverride {
    Loose(Loose),
    SwapWemId(u32),
}

impl Loose {
    pub(crate) fn from_zip_entry(e: &ZipEntryMeta) -> Self {
        Self {
            source: OverrideSource::ZipEntry {
                zip_path: e.zip_path.clone(),
                member: e.member.clone(),
                local_header_offset: e.local_header_offset,
                compressed_size: e.compressed_size,
                uncompressed_size: e.uncompressed_size,
                crc32: e.crc32,
                method: e.method,
            },
            size: e.uncompressed_size as u32,
            checksum: e.crc32,
        }
    }
    pub fn display_path(&self) -> String {
        match &self.source {
            OverrideSource::File(p) => p.display().to_string(),
            OverrideSource::ZipEntry {
                zip_path, member, ..
            } => format!("{}!/{member}", zip_path.display()),
        }
    }

    pub fn extension_lower(&self) -> Option<String> {
        let s = match &self.source {
            OverrideSource::File(p) => p.extension()?.to_str()?,
            OverrideSource::ZipEntry { member, .. } => {
                let file = member.rsplit('/').next().unwrap_or(member);
                file.rsplit_once('.')?.1
            }
        };
        Some(s.to_ascii_lowercase())
    }

    pub fn read(&self) -> Result<Vec<u8>, crate::myp::Error> {
        match &self.source {
            OverrideSource::File(path) => std::fs::read(path)
                .map_err(|e| crate::myp::Error::Io(format!("{}: {e}", path.display()))),
            OverrideSource::ZipEntry {
                zip_path,
                member,
                local_header_offset,
                compressed_size,
                uncompressed_size,
                crc32,
                method,
            } => crate::smm_zip::read_entry(&ZipEntryMeta {
                zip_path: zip_path.clone(),
                member: member.clone(),
                local_header_offset: *local_header_offset,
                compressed_size: *compressed_size,
                uncompressed_size: *uncompressed_size,
                crc32: *crc32,
                method: *method,
            }),
        }
    }

    pub fn read_prefix(&self, n: usize) -> Result<Vec<u8>, crate::myp::Error> {
        match &self.source {
            OverrideSource::File(path) => {
                use std::io::Read;
                let file = std::fs::File::open(path)
                    .map_err(|e| crate::myp::Error::Io(format!("{}: {e}", path.display())))?;
                let mut buf = Vec::with_capacity(n.min(self.size as usize));
                file.take(n as u64)
                    .read_to_end(&mut buf)
                    .map_err(|e| crate::myp::Error::Io(format!("{}: {e}", path.display())))?;
                Ok(buf)
            }
            OverrideSource::ZipEntry {
                zip_path,
                member,
                local_header_offset,
                compressed_size,
                uncompressed_size,
                crc32,
                method,
            } => crate::smm_zip::read_entry_prefix(
                &ZipEntryMeta {
                    zip_path: zip_path.clone(),
                    member: member.clone(),
                    local_header_offset: *local_header_offset,
                    compressed_size: *compressed_size,
                    uncompressed_size: *uncompressed_size,
                    crc32: *crc32,
                    method: *method,
                },
                n,
            ),
        }
    }
}

pub fn default_dir() -> Option<PathBuf> {
    if let Ok(p) = std::env::var("OPENHERO_OVERRIDE") {
        return Some(PathBuf::from(p));
    }
    Some(data_dir()?.join("override"))
}

/// OpenHero's own folder in the platform's data folder.
pub(crate) fn data_dir() -> Option<PathBuf> {
    let base = if cfg!(windows) {
        std::env::var_os("APPDATA").map(PathBuf::from)
    } else if cfg!(target_os = "macos") {
        std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Library/Application Support"))
    } else {
        std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
    };
    base.map(|b| b.join("OpenHero"))
}

pub(crate) fn fnv32(bytes: &[u8]) -> u32 {
    fnv32_update(0x811c_9dc5u32, bytes)
}

fn fnv32_update(mut h: u32, bytes: &[u8]) -> u32 {
    for &b in bytes {
        h = (h ^ b as u32).wrapping_mul(0x0100_0193);
    }
    h
}

/// Process-wide cache of `(file_len, modified_time, fnv32)` keyed by canonical
/// path so repeated override scans skip reading unchanged loose files from disk.
static LOOSE_HASH_CACHE: std::sync::LazyLock<
    std::sync::Mutex<HashMap<PathBuf, (u64, std::time::SystemTime, u32)>>,
> = std::sync::LazyLock::new(Default::default);

/// Maximum entries retained in [`LOOSE_HASH_CACHE`] before clearing to bound memory.
const LOOSE_HASH_CACHE_CAP: usize = 100_000;

/// Returns `(size, fnv32)` for a loose file, reusing [`LOOSE_HASH_CACHE`] when
/// the file's length and modification time are unchanged and streaming in 64 KiB
/// chunks on a miss to avoid large transient allocations.
fn hash_loose_file(path: &Path) -> std::io::Result<(u32, u32)> {
    use std::io::Read;

    let meta = std::fs::metadata(path)?;
    let len = meta.len();
    let mtime = meta.modified().ok();
    let canonical = mtime
        .as_ref()
        .map(|_| std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf()));

    if let (Some(mtime), Some(key)) = (mtime, canonical.as_ref())
        && let Ok(cache) = LOOSE_HASH_CACHE.lock()
        && let Some(&(cached_len, cached_mtime, cached_hash)) = cache.get(key)
        && cached_len == len
        && cached_mtime == mtime
    {
        return Ok((len as u32, cached_hash));
    }

    let mut file = std::fs::File::open(path)?;
    let mut buf = [0u8; 64 * 1024];
    let mut total: u64 = 0;
    let mut h = 0x811c_9dc5u32;
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        total += n as u64;
        h = fnv32_update(h, &buf[..n]);
    }

    if let (Some(mtime), Some(key)) = (mtime, canonical)
        && let Ok(mut cache) = LOOSE_HASH_CACHE.lock()
    {
        if cache.len() >= LOOSE_HASH_CACHE_CAP {
            cache.clear();
        }
        cache.insert(key, (total, mtime, h));
    }

    Ok((total as u32, h))
}

/// Every file, with its path relative to the folder its names are measured
/// from. A package (`package::is_package`) is walked for its `files/` only:
/// the rest of it is addon data, not game files.
fn walk(
    dir: &Path,
    base: &Path,
    owner: Option<&Path>,
    out: &mut Vec<(PathBuf, PathBuf, Option<PathBuf>)>,
) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<_> = rd.filter_map(|e| e.ok().map(|e| e.path())).collect();
    entries.sort();
    // The addon folder's own root, not a package's `files/`: the folders of a
    // addon's own data live there and are never game paths.
    let at_root = dir == base && owner.is_none();
    for p in entries {
        let hidden = p
            .file_name()
            .is_some_and(|n| n.to_string_lossy().starts_with('.'));
        if hidden {
            continue;
        }
        if p.is_dir() {
            if crate::package::is_package(&p) {
                let files = p.join("files");
                if files.is_dir() {
                    walk(&files, &files, Some(&p), out)
                }
            } else if at_root
                && matches!(
                    p.file_name().and_then(|n| n.to_str()),
                    Some("records" | "looks" | "items")
                )
            {
                // An addon's own folders, read by `overlay`, not files it
                // replaces: only the game's tree is a replacement.
            } else {
                walk(&p, base, owner, out)
            }
        } else {
            if at_root
                && p.extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case("zip"))
            {
                // `.zip` files at the override root are SMM packages scanned by `package::scan`.
                continue;
            }
            let rel = p.strip_prefix(base).unwrap_or(p.as_path()).to_path_buf();
            out.push((p, rel, owner.map(Path::to_path_buf)))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every file a walk of `root` finds, by its path relative to the folder
    /// its name is measured from.
    fn walked(root: &Path) -> Vec<String> {
        let mut found = vec![];
        walk(root, root, None, &mut found);
        found
            .iter()
            .map(|(_, rel, _)| rel.to_string_lossy().replace('\\', "/"))
            .collect()
    }

    #[test]
    fn a_bare_records_or_looks_folder_is_not_a_game_file() {
        let d = crate::tests::tempdir::Dir::new();
        let root = d.0.join("override");
        for dir in ["looks", "records", "items", "resources/art/looks"] {
            std::fs::create_dir_all(root.join(dir)).unwrap();
        }
        std::fs::write(root.join("looks/x.txt"), "body bfn\n").unwrap();
        std::fs::write(root.join("records/y.txt"), "record abl.one\n").unwrap();
        std::fs::write(root.join("items/z.txt"), "item a\n").unwrap();
        std::fs::write(root.join("resources/art/looks/z.dds"), b"dds").unwrap();
        std::fs::write(root.join("loose.dds"), b"dds").unwrap();
        assert_eq!(
            walked(&root),
            ["loose.dds", "resources/art/looks/z.dds"],
            "the mod's own folders are skipped; a nested path is the game's"
        );
        // A package keeps its `files/` a game tree, and its `looks/` beside
        // its `records/` is read by `overlay` rather than walked.
        let pkg = root.join("restyle");
        std::fs::create_dir_all(pkg.join("files")).unwrap();
        std::fs::create_dir_all(pkg.join("looks")).unwrap();
        std::fs::write(pkg.join("mod.txt"), "id restyle\n").unwrap();
        std::fs::write(pkg.join("looks/a.txt"), "body bfn\n").unwrap();
        std::fs::write(pkg.join("files/ui.dds"), b"dds").unwrap();
        assert_eq!(
            walked(&root),
            ["loose.dds", "resources/art/looks/z.dds", "ui.dds"],
            "a package's looks/ is not a file it replaces"
        );
    }
}

fn hash_name(p: &Path) -> Option<u64> {
    let stem = p.file_stem()?.to_str()?;
    (stem.len() == 16)
        .then(|| u64::from_str_radix(stem, 16).ok())
        .flatten()
}

/// What a scan of the addon folder found.
#[derive(Debug, Default)]
pub struct Scan {
    /// Every file replaced or added, by the hash it replaces.
    pub files: HashMap<u64, Loose>,
    /// Each package's own `files/`: the rows it won, to fold with its
    /// `records/` into one number, so co-op can name the addons that differ
    /// instead of only saying the sets do. Sorted.
    pub packages: Vec<(PathBuf, Vec<Row>)>,
    /// The same for loose files directly in the folder: the anonymous edit
    /// `docs/MODS.md` calls `_local`.
    pub local: Option<u64>,
    /// Anything to tell the player. Never fatal.
    pub notices: Vec<Notice>,
}

/// Scans `dir`: what each file replaces, what each of `loading` (the packages
/// to play with, in load order) changes, and anything to tell the player. A
/// folder that doesn't exist is no addons, not an error.
pub fn scan<S: std::hash::BuildHasher>(
    dir: &Path,
    names: &HashMap<u64, Box<str>, S>,
    loading: &[Package],
) -> Scan {
    let mut files = vec![];
    walk(dir, dir, None, &mut files);
    // Packages in their load order, then the loose files, over everything.
    let rank = |owner: &Option<PathBuf>| match owner {
        Some(p) => loading.iter().position(|l| &l.dir == p),
        None => Some(loading.len()),
    };
    // A package nested deeper than the folder's root is none (`package::scan`):
    // its files are loose ones.
    for (_, _, owner) in &mut files {
        if owner.as_ref().is_some_and(|p| p.parent() != Some(dir)) {
            *owner = None;
        }
    }
    files.retain(|(_, _, owner)| rank(owner).is_some());

    let has_zip_assets = loading
        .iter()
        .any(|p| p.format == AddonFormat::SwtorModManagerZip && !p.zip_assets.is_empty());
    if files.is_empty() && !has_zip_assets {
        return Scan::default();
    }

    // Collect only the basenames actually requested by flat non-hash loose
    // files or basename zip entries, then scan `names` once without allocating
    // a String for every non-matching entry.
    let mut needed_basenames: std::collections::HashSet<String> = std::collections::HashSet::new();
    for (f, rel, _) in &files {
        if rel.components().count() == 1
            && hash_name(f).is_none()
            && let Some(name) = f.file_name()
        {
            needed_basenames.insert(name.to_string_lossy().to_ascii_lowercase());
        }
    }
    for pkg in loading {
        if pkg.format == AddonFormat::SwtorModManagerZip {
            for asset in &pkg.zip_assets {
                if let ZipAssetTarget::Basename(base) = &asset.target {
                    needed_basenames.insert(base.to_ascii_lowercase());
                }
            }
        }
    }
    let mut by_base: HashMap<String, Vec<&str>> = HashMap::new();
    if !needed_basenames.is_empty() {
        let mut stack_buf = [0u8; 256];
        for n in names.values() {
            let base = n.rsplit('/').next().unwrap_or(n);
            if base.len() <= stack_buf.len() {
                for (dst, &src) in stack_buf[..base.len()].iter_mut().zip(base.as_bytes()) {
                    *dst = src.to_ascii_lowercase();
                }
                if let Ok(lower) = std::str::from_utf8(&stack_buf[..base.len()]) {
                    if let Some(key) = needed_basenames.get(lower) {
                        by_base.entry(key.clone()).or_default().push(n);
                    }
                    continue;
                }
            }
            let lower = base.to_ascii_lowercase();
            if needed_basenames.contains(&lower) {
                by_base.entry(lower).or_default().push(n);
            }
        }
    }

    enum Candidate<'a> {
        Disk { path: PathBuf, rel: PathBuf },
        Zip(&'a crate::smm_zip::ZipAssetOverride),
    }

    let mut items: Vec<(usize, Option<PathBuf>, Candidate<'_>)> =
        Vec::with_capacity(files.len() + 64);
    for (f, rel, owner) in files {
        let r = rank(&owner).unwrap();
        items.push((r, owner, Candidate::Disk { path: f, rel }));
    }
    for (idx, pkg) in loading.iter().enumerate() {
        if pkg.format == AddonFormat::SwtorModManagerZip {
            for asset in &pkg.zip_assets {
                items.push((idx, Some(pkg.dir.clone()), Candidate::Zip(asset)));
            }
        }
    }
    items.sort_by_key(|(r, _, _)| *r);

    let mut map = HashMap::new();
    // Who won each hash: a package, or the folder's own loose files.
    let mut winner: HashMap<u64, Option<PathBuf>> = HashMap::new();
    // Each file a package replaced and something later replaced again.
    let mut beaten: Vec<(u64, PathBuf)> = vec![];
    let mut notices = vec![];

    let resolve_base =
        |base: &str, file_for_notice: &Path, notices: &mut Vec<Notice>| -> Option<u64> {
            match by_base.get(base).map(|v| v.as_slice()) {
                Some([one]) => Some(hash::file_hash(one)),
                Some(many) => {
                    let mut candidates: Vec<String> = many.iter().map(|s| s.to_string()).collect();
                    candidates.sort();
                    notices.push(Notice::OverrideAmbiguous {
                        file: file_for_notice.to_path_buf(),
                        candidates,
                    });
                    None
                }
                None => {
                    notices.push(Notice::OverrideUnmatched {
                        file: file_for_notice.to_path_buf(),
                    });
                    None
                }
            }
        };

    for (_, owner, cand) in items {
        let (h, flat, loose) = match cand {
            Candidate::Disk { path: f, rel } => {
                let flat = rel.components().count() == 1;
                let target = if let Some(h) = hash_name(&f) {
                    Some(h)
                } else if !flat {
                    let path = format!("/{}", rel.to_string_lossy().replace('\\', "/"));
                    Some(hash::file_hash(&path))
                } else {
                    let base = f
                        .file_name()
                        .unwrap()
                        .to_string_lossy()
                        .to_ascii_lowercase();
                    resolve_base(&base, &f, &mut notices)
                };
                let Some(h) = target else { continue };
                let Ok((size, checksum)) = hash_loose_file(&f) else {
                    continue;
                };
                (
                    h,
                    flat,
                    Loose {
                        source: OverrideSource::File(f),
                        size,
                        checksum,
                    },
                )
            }
            Candidate::Zip(asset) => {
                let (target, flat) = match &asset.target {
                    ZipAssetTarget::Hash(h) => (Some(*h), false),
                    ZipAssetTarget::GamePath(p) => (Some(hash::file_hash(p)), false),
                    ZipAssetTarget::Basename(base) => {
                        let notice_path = asset.entry.zip_path.join(&asset.entry.member);
                        let lower = base.to_ascii_lowercase();
                        (resolve_base(&lower, &notice_path, &mut notices), true)
                    }
                };
                let Some(h) = target else { continue };
                (h, flat, Loose::from_zip_entry(&asset.entry))
            }
        };
        // Of one package's own files (or the loose ones), an exact (nested
        // or hash) file beats a flat one for the same target.
        if flat && winner.get(&h) == Some(&owner) {
            continue;
        }
        map.insert(h, loose);
        if let Some(Some(before)) = winner.insert(h, owner.clone())
            && owner.as_ref() != Some(&before)
        {
            beaten.push((h, before));
        }
    }
    let dir_to_id: HashMap<&Path, &str> = loading
        .iter()
        .map(|p| (p.dir.as_path(), p.id()))
        .collect();
    let id_of = |owner: Option<&PathBuf>| -> &str {
        owner
            .and_then(|dir| dir_to_id.get(dir.as_path()).copied())
            .unwrap_or(LOCAL)
    };
    let replaced = beaten.into_iter().map(|(h, loser)| {
        let name = names
            .get(&h)
            .map_or_else(|| format!("{h:016x}"), |n| n.to_string());
        let winner = winner.get(&h).and_then(Option::as_ref);
        (
            name,
            id_of(winner).to_string(),
            id_of(Some(&loser)).to_string(),
        )
    });
    notices.extend(conflicts(replaced));
    // Per owner, over the files it actually won: a flat file that lost to an
    // exact one is not part of what its package changes.
    let mut rows: std::collections::BTreeMap<Option<PathBuf>, Vec<Row>> = Default::default();
    for (h, l) in &map {
        rows.entry(winner.get(h).cloned().flatten())
            .or_default()
            .push((*h, l.size, l.checksum));
    }
    let mut packages = vec![];
    let mut local = None;
    for (owner, mut rows) in rows {
        rows.sort();
        match owner {
            Some(dir) => packages.push((dir, rows)),
            None => local = Some(fold(&rows)),
        }
    }
    Scan {
        files: map,
        packages,
        local,
        notices,
    }
}

/// What the loose files at the folder's own root are called beside the
/// packages' ids.
pub const LOCAL: &str = "_local";

/// One notice for each pair of addons that change the same things, from each
/// `(thing, winner's id, loser's id)`: a texture pack over another may share
/// thousands of files with it.
pub(crate) fn conflicts(found: impl Iterator<Item = (String, String, String)>) -> Vec<Notice> {
    let mut pairs: std::collections::BTreeMap<(String, String), Vec<String>> = Default::default();
    for (target, winner, loser) in found {
        pairs.entry((winner, loser)).or_default().push(target);
    }
    pairs
        .into_iter()
        .map(|((winner, loser), mut targets)| {
            targets.sort();
            targets.dedup();
            Notice::PackageConflict {
                targets,
                winner,
                loser,
            }
        })
        .collect()
}

/// One number for the whole addon set, for the manifest and co-op checks.
pub fn fingerprint(map: &HashMap<u64, Loose>) -> u64 {
    let mut rows: Vec<_> = map.iter().map(|(h, l)| (*h, l.size, l.checksum)).collect();
    rows.sort();
    fold(&rows)
}

/// One replaced file as a fingerprint sees it: the target's hash, its size,
/// and its contents' checksum.
pub type Row = (u64, u32, u32);

/// Folds rows, sorted, into one number. The same
/// construction as `hash::file_hash` and the archive fingerprints: stable
/// across platforms and Rust versions. Shared with `overlay`, so a package's
/// `records/` count the same way its `files/` do.
pub(crate) fn fold(rows: &[(u64, u32, u32)]) -> u64 {
    rows.iter()
        .fold(0xcbf2_9ce4_8422_2325u64, |acc, (h, s, c)| {
            let mut x = acc;
            for b in h
                .to_le_bytes()
                .iter()
                .chain(&s.to_le_bytes())
                .chain(&c.to_le_bytes())
            {
                x ^= *b as u64;
                x = x.wrapping_mul(0x100_0000_01b3);
            }
            x
        })
}
