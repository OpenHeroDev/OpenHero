//! Content-addressed disk store for derived and cached files.
//!
//! Adapted from KJK (`kjk-engine/kjk`, MIT).
//!
//! - **Where:** `OPENHERO_STORE`, then `OPENHERO_CACHE`, else the user's cache
//!   folder (`~/Library/Caches/OpenHero`, `$XDG_CACHE_HOME/OpenHero` or
//!   `~/.cache/OpenHero`, `%LOCALAPPDATA%\OpenHero`).
//! - **What:** files grouped by kind (such as `movies/v1`) and keyed by the
//!   BLAKE3 hash of the format word and inputs (`Key::of`).
//! - **How:** writes go to a temporary file beside the destination and are
//!   renamed into place, so readers never see a half-written file.
//! - **Use:** reading a file updates its modified time, so `gc` can remove
//!   files that have gone unused.
//! - **Formats:** a kind whose format version increases (for example
//!   `bake/area-v3`) lets `gc` remove older versions automatically.
//! - **Cap:** `cap` trims a kind down to a byte budget, removing the least
//!   recently used files first while keeping the newest file.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime};

/// A file's key: the hex BLAKE3 of what made it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Key(String);

impl Key {
    /// The key of the file `format` (the maker's name and version, bumped
    /// when its output changes) makes from `inputs`.
    pub fn of(format: &str, inputs: &[&[u8]]) -> Key {
        let mut hasher = blake3::Hasher::new();
        hasher.update(&(format.len() as u64).to_le_bytes());
        hasher.update(format.as_bytes());
        for input in inputs {
            hasher.update(&(input.len() as u64).to_le_bytes());
            hasher.update(input);
        }
        Key(hasher.finalize().to_hex().to_string())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// A key derived from a format tag, an install fingerprint, and a profile
    /// fingerprint (such as active mods or rule profiles).
    pub fn for_profile(
        format: &str,
        install_fingerprint: &str,
        profile_fingerprint: &str,
    ) -> Key {
        Key::of(
            format,
            &[
                install_fingerprint.as_bytes(),
                profile_fingerprint.as_bytes(),
            ],
        )
    }
}

/// The store at a root folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Store {
    root: PathBuf,
}

/// What one kind of file takes: how many files, and how many bytes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Usage {
    pub files: u64,
    pub bytes: u64,
}

/// OpenHero's folder for settings and saves, as `var` gives it.
///
/// Checks `OPENHERO_HOME` first, then the platform config directory
/// (`Application Support/OpenHero` on macOS, `%APPDATA%\OpenHero` on Windows,
/// `$XDG_CONFIG_HOME/OpenHero` or `~/.config/OpenHero` on Unix). If that
/// folder contains a `moved-to.txt` whose first line names an existing
/// directory, that directory is returned instead.
pub fn openhero_folder(var: impl Fn(&str) -> Option<String>) -> Option<PathBuf> {
    let set = |name: &str| {
        var(name)
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
    };
    if let Some(home) = set("OPENHERO_HOME") {
        return Some(home);
    }
    let base = if cfg!(target_os = "macos") {
        set("HOME").map(|home| home.join("Library").join("Application Support"))
    } else if cfg!(windows) {
        set("APPDATA")
    } else {
        set("XDG_CONFIG_HOME").or_else(|| set("HOME").map(|home| home.join(".config")))
    };
    let default = base.map(|base| base.join("OpenHero"))?;
    Some(moved_to(&default).unwrap_or(default))
}

/// The file in OpenHero's default folder that names the folder it was moved to.
pub const MOVED_TO: &str = "moved-to.txt";

/// The existing folder that the first line of `MOVED_TO` in `default` names.
fn moved_to(default: &Path) -> Option<PathBuf> {
    let text = fs::read_to_string(default.join(MOVED_TO)).ok()?;
    let first = text.lines().next()?.trim();
    let folder = PathBuf::from(first);
    (!first.is_empty() && folder.is_dir()).then_some(folder)
}

impl Store {
    /// The machine's store from the process environment, or `None` when no
    /// cache or home folder is set.
    pub fn open() -> Option<Store> {
        Store::root_from(|name| std::env::var(name).ok()).map(Store::at)
    }

    /// The store's root as `var` (the environment) gives it.
    pub fn root_from(var: impl Fn(&str) -> Option<String>) -> Option<PathBuf> {
        let set = |name: &str| {
            var(name)
                .filter(|value| !value.is_empty())
                .map(PathBuf::from)
        };
        if let Some(root) = set("OPENHERO_STORE").or_else(|| set("OPENHERO_CACHE")) {
            return Some(root);
        }
        let base = if cfg!(target_os = "macos") {
            set("HOME").map(|home| home.join("Library/Caches"))
        } else if cfg!(windows) {
            set("LOCALAPPDATA")
        } else {
            set("XDG_CACHE_HOME").or_else(|| set("HOME").map(|home| home.join(".cache")))
        };
        base.map(|base| base.join("OpenHero"))
    }

    /// The store at `root` (created on first write).
    pub fn at(root: impl Into<PathBuf>) -> Store {
        Store { root: root.into() }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Where `kind`'s file `key` lives (it may not exist yet).
    pub fn path(&self, kind: &str, key: &Key) -> PathBuf {
        self.root.join(kind).join(&key.0[..2]).join(&key.0)
    }

    /// The bytes of `kind`'s file `key`, if present (marked used).
    pub fn get(&self, kind: &str, key: &Key) -> Option<Vec<u8>> {
        let path = self.path(kind, key);
        let bytes = fs::read(&path).ok()?;
        mark_used(&path);
        Some(bytes)
    }

    /// Writes `bytes` as `kind`'s file `key` atomically and returns its path.
    pub fn put(&self, kind: &str, key: &Key, bytes: &[u8]) -> io::Result<PathBuf> {
        let path = self.path(kind, key);
        write_atomically(&path, bytes)?;
        Ok(path)
    }

    /// Returns `kind`'s file `key` if present, otherwise builds it with `make`
    /// and stores it. A write failure still returns the newly built bytes.
    pub fn get_or_make<E>(
        &self,
        kind: &str,
        key: &Key,
        make: impl FnOnce() -> Result<Vec<u8>, E>,
    ) -> Result<Vec<u8>, E> {
        if let Some(bytes) = self.get(kind, key) {
            return Ok(bytes);
        }
        let bytes = make()?;
        let _ = self.put(kind, key, &bytes);
        Ok(bytes)
    }

    /// A non-content-addressed file of `kind` named `name`.
    pub fn named(&self, kind: &str, name: &str) -> PathBuf {
        self.root.join(kind).join(name)
    }

    /// What each kind takes on disk, sorted by kind name.
    pub fn usage(&self) -> io::Result<Vec<(String, Usage)>> {
        let mut usage: std::collections::BTreeMap<String, Usage> = Default::default();
        for (path, meta) in files(&self.root)? {
            let kind = path
                .strip_prefix(&self.root)
                .ok()
                .and_then(|relative| relative.parent())
                .map(|parent| {
                    let keyed = path.file_name().is_some_and(|n| n.len() == 64)
                        && parent.file_name().is_some_and(|n| n.len() == 2);
                    let kind = if keyed { parent.parent() } else { Some(parent) };
                    kind.map_or_else(String::new, |kind| kind.display().to_string())
                })
                .unwrap_or_else(String::new);
            usage.entry(kind).or_default().add(&meta);
        }
        Ok(usage.into_iter().collect())
    }

    /// Removes every kind superseded by a newer format version, then removes
    /// every file unused for at least `unused`. With `dry_run`, counts what
    /// would be removed without deleting anything.
    pub fn gc(&self, unused: Duration, dry_run: bool) -> io::Result<Collected> {
        let mut collected = Collected {
            folders: self.superseded()?,
            ..Collected::default()
        };
        for folder in &collected.folders {
            for (path, meta) in files(folder)? {
                if dry_run || fs::remove_file(&path).is_ok() {
                    collected.superseded.add(&meta);
                }
            }
            if !dry_run {
                let _ = fs::remove_dir_all(folder);
            }
        }
        let now = SystemTime::now();
        for (path, meta) in files(&self.root)? {
            let used = meta.modified().unwrap_or(now);
            if collected
                .folders
                .iter()
                .any(|folder| path.starts_with(folder))
                || now.duration_since(used).unwrap_or(Duration::ZERO) < unused
            {
                continue;
            }
            if dry_run || fs::remove_file(&path).is_ok() {
                collected.unused.add(&meta);
            }
        }
        Ok(collected)
    }

    /// Removes `kind`'s least recently used files until it fits within `bytes`,
    /// always keeping the most recent file regardless of size.
    pub fn cap(&self, kind: &str, bytes: u64) -> io::Result<Usage> {
        let mut found = files(&self.root.join(kind))?;
        found.sort_by_key(|(path, meta)| (meta.modified().ok(), path.clone()));
        let mut total: u64 = found.iter().map(|(_, meta)| meta.len()).sum();
        let mut removed = Usage::default();
        for (path, meta) in found.iter().take(found.len().saturating_sub(1)) {
            if total <= bytes {
                break;
            }
            if fs::remove_file(path).is_ok() {
                total -= meta.len();
                removed.add(meta);
            }
        }
        Ok(removed)
    }

    /// Kind folders superseded by a higher `-v<N>` sibling.
    pub fn superseded(&self) -> io::Result<Vec<PathBuf>> {
        let mut found = Vec::new();
        let mut folders = vec![self.root.clone()];
        while let Some(folder) = folders.pop() {
            let entries = match fs::read_dir(&folder) {
                Ok(entries) => entries,
                Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
                Err(error) => return Err(error),
            };
            let mut children = Vec::new();
            for entry in entries {
                let entry = entry?;
                if entry.file_type()?.is_dir() {
                    let name = entry.file_name().to_string_lossy().into_owned();
                    children.push((is_kind(&entry.path())?, name));
                }
            }
            let mut newest: std::collections::BTreeMap<&str, u32> = Default::default();
            for (name, version) in children
                .iter()
                .filter(|(kind, _)| *kind)
                .filter_map(|(_, child)| versioned(child))
            {
                let highest = newest.entry(name).or_default();
                *highest = (*highest).max(version);
            }
            for (kind, child) in &children {
                let old = *kind
                    && match versioned(child) {
                        Some((name, version)) => version < newest[name],
                        None => newest.contains_key(child.as_str()),
                    };
                let path = folder.join(child);
                if old {
                    found.push(path);
                } else {
                    folders.push(path);
                }
            }
        }
        found.sort();
        Ok(found)
    }
}

/// Summary of what `Store::gc` removed (or would remove in dry-run mode).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Collected {
    pub folders: Vec<PathBuf>,
    pub superseded: Usage,
    pub unused: Usage,
}

impl Usage {
    fn add(&mut self, meta: &fs::Metadata) {
        self.files += 1;
        self.bytes += meta.len();
    }
}

/// Whether `folder` holds keyed files only (two-hex-digit buckets).
fn is_kind(folder: &Path) -> io::Result<bool> {
    let mut any = false;
    for entry in fs::read_dir(folder)? {
        let entry = entry?;
        let name = entry.file_name();
        let keyed = name.len() == 2
            && name
                .to_string_lossy()
                .bytes()
                .all(|b| b.is_ascii_hexdigit());
        if !keyed || !entry.file_type()?.is_dir() {
            return Ok(false);
        }
        any = true;
    }
    Ok(any)
}

/// A kind folder's name and format version: `area-v3` is `("area", 3)`.
fn versioned(folder: &str) -> Option<(&str, u32)> {
    let (name, version) = folder.rsplit_once("-v")?;
    if name.is_empty() || !version.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some((name, version.parse().ok()?))
}

/// Every non-temporary file under `root`, sorted by path.
fn files(root: &Path) -> io::Result<Vec<(PathBuf, fs::Metadata)>> {
    let mut found = Vec::new();
    let mut folders = vec![root.to_path_buf()];
    while let Some(folder) = folders.pop() {
        let entries = match fs::read_dir(&folder) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error),
        };
        for entry in entries {
            let entry = entry?;
            let meta = entry.metadata()?;
            let path = entry.path();
            if meta.is_dir() {
                folders.push(path);
            } else if !is_temporary(&path) {
                found.push((path, meta));
            }
        }
    }
    found.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(found)
}

const TEMPORARY: &str = ".openhero-tmp";

fn is_temporary(path: &Path) -> bool {
    path.extension().is_some_and(|ext| ext == &TEMPORARY[1..])
}

/// Writes `bytes` to `path` through a temporary file beside it renamed into
/// place, so readers see either the old file or the complete new one.
pub fn write_atomically(path: &Path, bytes: &[u8]) -> io::Result<()> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let name = path
        .file_name()
        .map_or_else(String::new, |name| name.to_string_lossy().into_owned());
    let temporary = path.with_file_name(format!(
        "{name}.{}-{}{TEMPORARY}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    fs::write(&temporary, bytes)?;
    fs::rename(&temporary, path).inspect_err(|_| {
        let _ = fs::remove_file(&temporary);
    })
}

/// Renames an unreadable file aside to `<name>.bad` (or `.bad-2`, etc.).
pub fn set_aside(path: &Path) -> io::Result<PathBuf> {
    let name = path
        .file_name()
        .map_or_else(String::new, |name| name.to_string_lossy().into_owned());
    let mut aside = path.with_file_name(format!("{name}.bad"));
    for n in 2.. {
        if !aside.exists() {
            break;
        }
        aside = path.with_file_name(format!("{name}.bad-{n}"));
    }
    fs::rename(path, &aside)?;
    Ok(aside)
}

/// Updates `path`'s modified time to now for LRU and `gc` tracking,
/// skipping the write when the file was already touched within the last 24 hours.
fn mark_used(path: &Path) {
    const DAY_SECS: u64 = 24 * 60 * 60;
    let now = SystemTime::now();
    if let Ok(meta) = fs::metadata(path)
        && let Ok(modified) = meta.modified()
        && let Ok(age) = now.duration_since(modified)
        && age.as_secs() < DAY_SECS
    {
        return;
    }
    if let Ok(file) = fs::File::options().append(true).open(path) {
        let _ = file.set_modified(now);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(label: &str) -> PathBuf {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "openhero-store-test-{label}-{}-{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn key_separates_format_and_inputs() {
        let a = Key::of("fmt-v1", &[b"ab", b"c"]);
        let b = Key::of("fmt-v1", &[b"a", b"bc"]);
        let c = Key::of("fmt-v2", &[b"ab", b"c"]);
        assert_ne!(a, b);
        assert_ne!(a, c);
        assert_eq!(a.as_str().len(), 64);
    }

    #[test]
    fn profile_key_round_trip_in_store() {
        let root = temp_dir("profile_key");
        let store = Store::at(&root);
        let k1 = Key::for_profile("item_catalog-v1", "install-abc", "profile-1");
        let k2 = Key::for_profile("item_catalog-v1", "install-abc", "profile-2");
        let k3 = Key::for_profile("item_catalog-v1", "install-xyz", "profile-1");
        assert_ne!(k1, k2);
        assert_ne!(k1, k3);

        store.put("item_catalog-v1", &k1, b"catalog-bytes").unwrap();
        assert_eq!(
            store.get("item_catalog-v1", &k1).as_deref(),
            Some(&b"catalog-bytes"[..])
        );
        assert_eq!(store.get("item_catalog-v1", &k2), None);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn put_get_and_get_or_make_round_trip() {
        let root = temp_dir("roundtrip");
        let store = Store::at(&root);
        let key = Key::of("test-v1", &[b"hello"]);
        assert_eq!(store.get("items-v1", &key), None);

        let built = store
            .get_or_make::<()>("items-v1", &key, || Ok(b"payload".to_vec()))
            .unwrap();
        assert_eq!(built, b"payload");
        assert_eq!(
            store.get("items-v1", &key).as_deref(),
            Some(&b"payload"[..])
        );

        let mut called = false;
        let cached = store
            .get_or_make::<()>("items-v1", &key, || {
                called = true;
                Ok(b"other".to_vec())
            })
            .unwrap();
        assert!(!called);
        assert_eq!(cached, b"payload");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn gc_removes_superseded_versions() {
        let root = temp_dir("gc");
        let store = Store::at(&root);
        let k1 = Key::of("v1", &[b"x"]);
        let k2 = Key::of("v2", &[b"x"]);
        store.put("bake/area-v1", &k1, b"old").unwrap();
        store.put("bake/area-v2", &k2, b"new").unwrap();

        let dry = store.gc(Duration::from_secs(3600), true).unwrap();
        assert_eq!(dry.superseded.files, 1);
        assert!(store.get("bake/area-v1", &k1).is_some());

        let live = store.gc(Duration::from_secs(3600), false).unwrap();
        assert_eq!(live.superseded.files, 1);
        assert!(store.get("bake/area-v1", &k1).is_none());
        assert_eq!(store.get("bake/area-v2", &k2).as_deref(), Some(&b"new"[..]));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn root_from_prefers_openhero_env_vars() {
        let from_store = Store::root_from(|k| match k {
            "OPENHERO_STORE" => Some("/custom/store".into()),
            "OPENHERO_CACHE" => Some("/custom/cache".into()),
            _ => None,
        });
        assert_eq!(from_store, Some(PathBuf::from("/custom/store")));

        let from_cache = Store::root_from(|k| match k {
            "OPENHERO_CACHE" => Some("/custom/cache".into()),
            _ => None,
        });
        assert_eq!(from_cache, Some(PathBuf::from("/custom/cache")));
    }

    #[test]
    fn set_aside_numbers_collisions() {
        let root = temp_dir("aside");
        let p = root.join("data.bin");
        fs::write(&p, b"1").unwrap();
        let a1 = set_aside(&p).unwrap();
        assert_eq!(a1.file_name().unwrap(), "data.bin.bad");
        fs::write(&p, b"2").unwrap();
        let a2 = set_aside(&p).unwrap();
        assert_eq!(a2.file_name().unwrap(), "data.bin.bad-2");
        let _ = fs::remove_dir_all(&root);
    }
}
