//! Addon packages: a folder of the override folder with an `addon.txt`
//! (`docs/MODS.md`). Addons were called mods, and a package that still has
//! the old `mod.txt` loads the same.
//!
//! The folder on its own only substitutes files (`overrides`). A manifest
//! says what the addon is, so a half-written one is reported instead of
//! silently half-applied, and two addons that touch one file have a stated
//! order instead of whichever the file system hands over first.
//!
//! Reading follows the project's other text formats: one `key value` per
//! line, `#` to the end of the line is a comment, blank lines ignored,
//! unknown keys an error rather than something to guess at.
//!
//! Only the manifest is read here. `records/` overlays and `looks/` appearance
//! records are read by `overlay` and folded into each package's fingerprint;
//! `data/` is described in `docs/MODS.md` and nothing applies it yet.

use crate::Notice;
use crate::profile::Profile;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// The file that makes a folder a package.
pub const MANIFEST: &str = "addon.txt";

/// The manifest's name from when addons were called mods. Read when a folder
/// has no [`MANIFEST`].
pub const OLD_MANIFEST: &str = "mod.txt";

/// The manifest of the package in `dir`, if it is one.
pub fn manifest_path(dir: &Path) -> Option<PathBuf> {
    [MANIFEST, OLD_MANIFEST]
        .iter()
        .map(|name| dir.join(name))
        .find(|p| p.is_file())
}

/// Whether `dir` is an addon package.
pub fn is_package(dir: &Path) -> bool {
    manifest_path(dir).is_some()
}

/// Whether an addon can make two players' simulations differ.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Affects {
    /// Textures, meshes, sounds: never changes what the sim does.
    #[default]
    Cosmetic,
    /// Edits values the sim reads, so co-op peers must be told.
    Sim,
}

/// A package's manifest, read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Manifest {
    pub id: String,
    pub name: String,
    pub version: Option<String>,
    pub author: Option<String>,
    pub description: Option<String>,
    pub affects: Affects,
    /// Ids that must also be present, or this package is left out.
    pub requires: Vec<String>,
    /// Ids this package loads after. Ordering only: not a requirement.
    pub after: Vec<String>,
    /// Relative paths to `.menu.txt` UI definitions declared by this addon.
    pub ui_menus: Vec<String>,
}

impl Manifest {
    /// Whether the package carries anything that changes what the sim reads.
    /// A package declaring itself cosmetic while holding these is reported.
    pub fn carries_sim(&self, dir: &Path) -> bool {
        dir.join("records").is_dir() || dir.join("data").is_dir()
    }
}

/// Why a manifest could not be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManifestError {
    /// 1-based line, or 0 when the whole file is at fault.
    pub line: usize,
    pub message: String,
}

impl std::fmt::Display for ManifestError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.line == 0 {
            write!(f, "{}", self.message)
        } else {
            write!(f, "line {}: {}", self.line, self.message)
        }
    }
}

impl std::error::Error for ManifestError {}

/// Reads an `addon.txt`:
///
/// ```text
/// # sith-tuning/addon.txt
/// id sith-tuning
/// name Sith Tuning
/// version 0.3
/// author nobody
/// description Shortens Force Lightning and widens its zap.
/// affects sim
/// requires base-traits
/// after core-hud
/// ```
///
/// `id` is required; `name` falls back to it. Every other key is optional.
pub fn parse(text: &str) -> Result<Manifest, ManifestError> {
    let mut m = Manifest {
        id: String::new(),
        name: String::new(),
        version: None,
        author: None,
        description: None,
        affects: Affects::Cosmetic,
        requires: vec![],
        after: vec![],
        ui_menus: vec![],
    };
    let mut seen: BTreeSet<String> = BTreeSet::new();
    for (n, raw) in text.lines().enumerate() {
        let line = raw.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        let n = n + 1;
        let err = |message: String| ManifestError { line: n, message };
        let (key, value) = if let Some((k, v)) = line.split_once('=')
            && !k.trim().contains(char::is_whitespace)
        {
            (k.trim(), v.trim())
        } else {
            let (k, v) = line
                .split_once(char::is_whitespace)
                .map_or((line, ""), |(k, v)| (k, v.trim()));
            let v = v.strip_prefix('=').map_or(v, str::trim);
            (k, v)
        };
        if !seen.insert(key.to_string()) {
            return Err(err(format!("`{key}` given twice")));
        }
        if value.is_empty() {
            return Err(err(format!("`{key}` with no value")));
        }
        match key {
            "id" => m.id = value.to_string(),
            "name" => m.name = value.to_string(),
            "version" => m.version = Some(value.to_string()),
            "author" => m.author = Some(value.to_string()),
            "description" => m.description = Some(value.to_string()),
            "affects" => {
                m.affects = match value {
                    "sim" => Affects::Sim,
                    "cosmetic" => Affects::Cosmetic,
                    other => {
                        return Err(err(format!(
                            "`affects` is `sim` or `cosmetic`, not `{other}`"
                        )));
                    }
                }
            }
            "requires" => m.requires = ids(value),
            "after" => m.after = ids(value),
            "ui_menus" => m.ui_menus = parse_string_list(value).map_err(err)?,
            other => return Err(err(format!("unknown key `{other}`"))),
        }
    }
    if m.id.is_empty() {
        return Err(ManifestError {
            line: 0,
            message: "no `id` line".to_string(),
        });
    }
    if let Some(problem) = id_problem(&m.id) {
        return Err(ManifestError {
            line: 0,
            message: format!("`id {}`: {problem}", m.id),
        });
    }
    if m.name.is_empty() {
        m.name = m.id.clone();
    }
    Ok(m)
}

/// A list of ids: separated by commas, spaces or both, in the order written.
fn ids(value: &str) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for id in value.split(|c: char| c == ',' || c.is_whitespace()) {
        if !id.is_empty() && !out.iter().any(|seen| seen == id) {
            out.push(id.to_string());
        }
    }
    out
}

/// Parses a `ui_menus` value in either bracketed array form
/// (`["ui/dps_meter.menu.txt", "ui/other.menu.txt"]`) or bare comma/space list
/// form (`ui/dps_meter.menu.txt, ui/other.menu.txt`), normalizing slashes,
/// rejecting empty, absolute, or `..` traversal paths, and deduplicating entries.
fn parse_string_list(value: &str) -> Result<Vec<String>, String> {
    let normalize = |raw: &str| -> Result<String, String> {
        let norm = raw.trim().replace('\\', "/");
        if norm.is_empty() {
            return Err("`ui_menus` contains an empty path".to_string());
        }
        if norm.starts_with('/')
            || norm.as_bytes().get(1) == Some(&b':')
            || norm.split('/').any(|seg| seg == "..")
        {
            return Err(format!(
                "`ui_menus` path `{raw}` must be relative and must not contain `..`"
            ));
        }
        let collapsed: Vec<&str> = norm.split('/').filter(|seg| !seg.is_empty()).collect();
        if collapsed.is_empty() {
            return Err("`ui_menus` contains an empty path".to_string());
        }
        Ok(collapsed.join("/"))
    };
    let trimmed = value.trim();
    if let Some(after_open) = trimmed.strip_prefix('[') {
        let Some(inner) = after_open.strip_suffix(']') else {
            return Err("`ui_menus` list is missing closing `]`".to_string());
        };
        let mut out = Vec::new();
        for raw_item in inner.split(',') {
            let item = raw_item.trim();
            if item.is_empty() {
                continue;
            }
            let unquoted = item
                .strip_prefix('"')
                .and_then(|s| s.strip_suffix('"'))
                .or_else(|| item.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')))
                .unwrap_or(item);
            let norm = normalize(unquoted)?;
            if !out.iter().any(|seen| seen == &norm) {
                out.push(norm);
            }
        }
        return Ok(out);
    }
    let mut out = Vec::new();
    for raw in ids(trimmed) {
        let norm = normalize(&raw)?;
        if !out.iter().any(|seen| seen == &norm) {
            out.push(norm);
        }
    }
    Ok(out)
}

/// What is wrong with an id it cannot have, if anything: lower case, and
/// `[a-z0-9._-]` after a leading letter or digit.
fn id_problem(id: &str) -> Option<String> {
    let mut chars = id.chars();
    let first = chars.next()?;
    if !first.is_ascii_lowercase() && !first.is_ascii_digit() {
        return Some("must start with a lower-case letter or a digit".into());
    }
    for c in std::iter::once(first).chain(chars) {
        if !(c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '_' | '-')) {
            return Some("only lower-case letters, digits, `.`, `_` and `-`".into());
        }
    }
    None
}

/// Whether an addon came from an OpenHero directory or an SMM `.zip` archive.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AddonFormat {
    #[default]
    OpenHero,
    SwtorModManagerZip,
}

/// Returns `true` if `ext` (case-insensitive, without leading dot) is a
/// hot-reloadable texture, model, material, or FX asset.
pub fn is_hot_reloadable_ext(ext: &str) -> bool {
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "dds" | "gr2" | "mat" | "tex" | "fxspec" | "prt" | "clo" | "xml" | "rul"
    )
}

fn zip_asset_ext(asset: &crate::smm_zip::ZipAssetOverride) -> Option<&str> {
    fn from_path(p: &str) -> Option<&str> {
        p.rsplit('/')
            .next()
            .unwrap_or(p)
            .rsplit_once('.')
            .map(|(_, e)| e)
    }
    match &asset.target {
        crate::smm_zip::ZipAssetTarget::GamePath(p) => {
            from_path(p).or_else(|| from_path(&asset.entry.member))
        }
        crate::smm_zip::ZipAssetTarget::Hash(_) => from_path(&asset.entry.member),
        crate::smm_zip::ZipAssetTarget::Basename(b) => {
            from_path(b).or_else(|| from_path(&asset.entry.member))
        }
    }
}

fn count_and_check_files(dir: &Path, count: &mut usize, all_hot_reloadable: &mut bool) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in rd.filter_map(|e| e.ok()) {
        let p = entry.path();
        if p.file_name()
            .is_some_and(|n| n.to_string_lossy().starts_with('.'))
        {
            continue;
        }
        if p.is_dir() {
            count_and_check_files(&p, count, all_hot_reloadable);
        } else {
            *count += 1;
            let ok = p
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(is_hot_reloadable_ext);
            if !ok {
                *all_hot_reloadable = false;
            }
        }
    }
}

fn classify_openhero_package(dir: &Path, manifest: &Manifest) -> (bool, usize) {
    let mut file_count = 0usize;
    let mut all_hot_reloadable = true;
    let files_dir = dir.join("files");
    if files_dir.is_dir() {
        count_and_check_files(&files_dir, &mut file_count, &mut all_hot_reloadable);
    }
    let has_restart_dir = ["records", "looks", "items", "nodes", "data", "saber-parts"]
        .iter()
        .any(|d| dir.join(d).is_dir());
    let live_reloadable = all_hot_reloadable
        && !has_restart_dir
        && manifest.ui_menus.is_empty()
        && manifest.affects != Affects::Sim;
    (live_reloadable, file_count)
}

/// A package found in the addon folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Package {
    pub dir: PathBuf,
    pub manifest: Manifest,
    /// What this package's own `files/` replace and `records/` say, folded
    /// into one number, so an addon can be recognised on its own: co-op names
    /// the ids that differ instead of only saying the sets do. 0 only when
    /// the package changes nothing.
    pub fingerprint: u64,
    pub format: AddonFormat,
    pub live_reloadable: bool,
    pub requires_restart: bool,
    pub description: String,
    pub author: String,
    pub version: String,
    pub file_count: usize,
    pub node_override_count: usize,
    pub wem_override_count: usize,
    pub zip_assets: Vec<crate::smm_zip::ZipAssetOverride>,
    pub zip_node_overrides: Vec<crate::smm_zip::ZipNodeOverride>,
    pub zip_wem_overrides: Vec<crate::smm_zip::ZipWemOverride>,
}

impl Package {
    pub fn id(&self) -> &str {
        &self.manifest.id
    }
}

/// Which addons differ between two players: the ids whose fingerprint is not
/// the same on both sides, including an addon only one of them has. Sorted, so
/// both read the same list.
pub fn differing(a: &[(&str, u64)], b: &[(&str, u64)]) -> Vec<String> {
    let of = |list: &[(&str, u64)], id: &str| list.iter().find(|(i, _)| *i == id).map(|(_, f)| *f);
    let ids: BTreeSet<&str> = a
        .iter()
        .map(|(id, _)| *id)
        .chain(b.iter().map(|(id, _)| *id))
        .collect();
    ids.into_iter()
        .filter(|id| of(a, id) != of(b, id))
        .map(str::to_string)
        .collect()
}

/// What a scan of the override folder's packages found.
#[derive(Debug, Default)]
pub struct Scan {
    /// The packages to play with, in load order.
    pub packages: Vec<Package>,
    /// The ones the player has turned off, by folder name. Nothing of theirs
    /// is used, and nothing is said about what may be wrong with them.
    pub off: Vec<Package>,
    /// Anything to tell the player. Never fatal.
    pub notices: Vec<Notice>,
}

/// Reads every package directly under `dir`: those `profile` has on, in load
/// order, those it has off, and what is wrong with them. A folder nested
/// deeper is not a package: it is a loose file's path, as before
/// (`overrides`). Problems are `Notice`s and a broken package is simply left
/// out; the game still runs.
pub fn scan(dir: &Path, profile: &Profile) -> Scan {
    let mut notices = vec![];
    let mut found: Vec<Package> = vec![];
    let mut off: Vec<Package> = vec![];
    let Ok(rd) = std::fs::read_dir(dir) else {
        return Scan::default();
    };
    let mut entries: Vec<PathBuf> = rd.filter_map(|e| e.ok().map(|e| e.path())).collect();
    entries.sort();
    for path in entries {
        if path.is_file()
            && path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("zip"))
        {
            let file = path
                .file_name()
                .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
            let scanned = match crate::smm_zip::scan_zip(&path) {
                Ok(s) => s,
                Err(message) => {
                    notices.push(Notice::PackageBroken {
                        dir: path.clone(),
                        file,
                        line: 0,
                        message,
                    });
                    continue;
                }
            };
            let file_count = scanned.assets.len();
            let node_override_count = scanned.node_overrides.len();
            let wem_override_count = scanned.wem_overrides.len();
            let all_assets_hot = scanned
                .assets
                .iter()
                .all(|a| zip_asset_ext(a).is_some_and(is_hot_reloadable_ext));
            let all_nodes_npp = scanned
                .node_overrides
                .iter()
                .all(|n| n.gom_fqn.to_ascii_lowercase().starts_with("npp."));
            let live_reloadable = all_assets_hot && all_nodes_npp;
            let requires_restart = !live_reloadable;
            let manifest = Manifest {
                id: scanned.id,
                name: scanned.name,
                version: None,
                author: None,
                description: if scanned.description.is_empty() {
                    None
                } else {
                    Some(scanned.description.clone())
                },
                affects: Affects::Cosmetic,
                requires: vec![],
                after: vec![],
                ui_menus: vec![],
            };
            let pkg = Package {
                dir: path,
                manifest,
                fingerprint: 0,
                format: AddonFormat::SwtorModManagerZip,
                live_reloadable,
                requires_restart,
                description: scanned.description,
                author: String::new(),
                version: String::new(),
                file_count,
                node_override_count,
                wem_override_count,
                zip_assets: scanned.assets,
                zip_node_overrides: scanned.node_overrides,
                zip_wem_overrides: scanned.wem_overrides,
            };
            if !profile.is_on(pkg.id()) {
                off.push(pkg);
            } else {
                found.push(pkg);
            }
            continue;
        }
        if !path.is_dir() {
            continue;
        }
        let Some(manifest_file) = manifest_path(&path) else {
            continue;
        };
        let file = manifest_file
            .file_name()
            .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
        let manifest = match std::fs::read_to_string(&manifest_file) {
            Ok(text) => match parse(&text) {
                Ok(m) => m,
                Err(e) => {
                    notices.push(Notice::PackageBroken {
                        dir: path.clone(),
                        file,
                        line: e.line,
                        message: e.message,
                    });
                    continue;
                }
            },
            Err(e) => {
                notices.push(Notice::PackageBroken {
                    dir: path.clone(),
                    file,
                    line: 0,
                    message: format!("cannot be read ({e})"),
                });
                continue;
            }
        };
        let (live_reloadable, file_count) = classify_openhero_package(&path, &manifest);
        let requires_restart = !live_reloadable;
        let description = manifest.description.clone().unwrap_or_default();
        let author = manifest.author.clone().unwrap_or_default();
        let version = manifest.version.clone().unwrap_or_default();
        let pkg = Package {
            dir: path.clone(),
            manifest,
            fingerprint: 0,
            format: AddonFormat::OpenHero,
            live_reloadable,
            requires_restart,
            description,
            author,
            version,
            file_count,
            node_override_count: 0,
            wem_override_count: 0,
            zip_assets: vec![],
            zip_node_overrides: vec![],
            zip_wem_overrides: vec![],
        };
        if !profile.is_on(pkg.id()) {
            off.push(pkg);
            continue;
        }
        // The folder may be renamed; the id is the identity, so a mismatch
        // is worth saying and not worth breaking the addon over.
        if let Some(folder) = path.file_name().map(|n| n.to_string_lossy().into_owned())
            && folder != pkg.manifest.id
        {
            notices.push(Notice::PackageIdMismatch {
                dir: path,
                id: pkg.manifest.id.clone(),
                folder,
            });
        }
        found.push(pkg);
    }
    // One id, one package: the first by folder name is the one that loads.
    let mut by_id: BTreeMap<String, Vec<PathBuf>> = BTreeMap::new();
    for p in &found {
        by_id
            .entry(p.id().to_string())
            .or_default()
            .push(p.dir.clone());
    }
    for (id, dirs) in &by_id {
        if dirs.len() > 1 {
            notices.push(Notice::PackageDuplicateId {
                id: id.clone(),
                dirs: dirs.clone(),
            });
        }
    }
    let mut seen: BTreeSet<String> = BTreeSet::new();
    let mut kept: Vec<Package> = found
        .into_iter()
        .filter(|p| seen.insert(p.id().to_string()))
        .collect();
    // What is in the folder at all, on or off: a needed addon that is not
    // here is a different thing to fix from one that is turned off.
    let present: BTreeSet<String> = by_id
        .into_keys()
        .chain(off.iter().map(|p| p.id().to_string()))
        .collect();
    // Leaving one out may leave out what needs it in turn, so go round until
    // everything left has what it needs.
    loop {
        let loading: BTreeSet<String> = kept.iter().map(|p| p.id().to_string()).collect();
        let before = kept.len();
        kept.retain(|p| {
            let (inactive, missing): (Vec<String>, Vec<String>) = p
                .manifest
                .requires
                .iter()
                .filter(|r| !loading.contains(*r))
                .cloned()
                .partition(|r| present.contains(r));
            let id = p.id().to_string();
            if !missing.is_empty() {
                notices.push(Notice::PackageMissingRequires { id, missing });
                return false;
            }
            if !inactive.is_empty() {
                notices.push(Notice::PackageRequiresInactive { id, inactive });
                return false;
            }
            true
        });
        if kept.len() == before {
            break;
        }
    }
    let mut enabled: Vec<Package> = vec![];
    for p in kept {
        if p.manifest.affects == Affects::Cosmetic && p.manifest.carries_sim(&p.dir) {
            notices.push(Notice::PackageCosmeticButSim {
                id: p.id().to_string(),
            });
        }
        enabled.push(p);
    }
    let packages = order(enabled, &mut notices);
    Scan {
        packages,
        off,
        notices,
    }
}

/// The load order: `after` edges first, then what is unrelated by `id`
/// ascending. A cycle is reported and its members ordered by `id`, so one
/// folder always produces one game.
fn order(mut packages: Vec<Package>, notices: &mut Vec<Notice>) -> Vec<Package> {
    packages.sort_by(|a, b| a.manifest.id.cmp(&b.manifest.id));
    let rank: BTreeMap<String, usize> = packages
        .iter()
        .enumerate()
        .map(|(i, p)| (p.id().to_string(), i))
        .collect();
    // `before[i]`: packages that must load before package i.
    let before: Vec<Vec<usize>> = packages
        .iter()
        .map(|p| {
            p.manifest
                .after
                .iter()
                .filter_map(|a| rank.get(a).copied())
                .filter(|j| *j != rank[p.id()])
                .collect()
        })
        .collect();
    let mut placed = vec![false; packages.len()];
    let mut out: Vec<Package> = vec![];
    while let Some(i) =
        (0..packages.len()).find(|i| !placed[*i] && before[*i].iter().all(|j| placed[*j]))
    {
        placed[i] = true;
        out.push(packages[i].clone());
    }
    if out.len() < packages.len() {
        let cycle: Vec<String> = packages
            .iter()
            .zip(&placed)
            .filter(|(_, placed)| !**placed)
            .map(|(p, _)| p.id().to_string())
            .collect();
        notices.push(Notice::PackageOrderCycle { ids: cycle });
        for (p, placed) in packages.iter().zip(&placed) {
            if !placed {
                out.push(p.clone());
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every package of a folder nobody has turned anything off in.
    fn scan(dir: &Path) -> (Vec<Package>, Vec<Notice>) {
        let found = super::scan(dir, &Profile::default());
        assert!(found.off.is_empty());
        (found.packages, found.notices)
    }

    const TUNING: &str = "\
# an addon, as a player would write one
id sith-tuning
name Sith Tuning
version 0.3
author nobody
description Shortens Force Lightning.   # trailing comment
affects sim
requires base-traits, core
after core-hud
";

    #[test]
    fn reads_a_manifest() {
        let m = parse(TUNING).expect("manifest");
        assert_eq!(m.id, "sith-tuning");
        assert_eq!(m.name, "Sith Tuning");
        assert_eq!(m.version.as_deref(), Some("0.3"));
        assert_eq!(m.affects, Affects::Sim);
        assert_eq!(m.requires, ["base-traits", "core"]);
        assert_eq!(m.after, ["core-hud"]);
    }

    #[test]
    fn the_smallest_manifest_is_an_id() {
        let m = parse("id x\n").expect("manifest");
        assert_eq!(m.name, "x", "name falls back to the id");
        assert_eq!(m.affects, Affects::Cosmetic, "cosmetic unless it says");
        assert!(m.requires.is_empty() && m.after.is_empty());
    }

    #[test]
    fn refuses_what_it_cannot_read() {
        let bad = |text: &str| parse(text).expect_err(text).to_string();
        assert!(bad("name A mod\n").contains("no `id`"));
        assert!(bad("id\n").contains("no value"));
        assert!(bad("id x\nspeed fast\n").contains("unknown key `speed`"));
        assert!(bad("id x\nid y\n").contains("`id` given twice"));
        assert!(bad("id X\n").contains("must start with a lower-case"));
        assert!(bad("id a b\n").contains("id a"));
        assert!(bad("id x\naffects both\n").contains("`sim` or `cosmetic`"));
        // A line is reported where it is, so `check` can point at it.
        assert!(parse("id x\nbogus\n").unwrap_err().line == 2);
    }

    fn folder(root: &Path, name: &str, text: &str) -> PathBuf {
        let p = root.join(name);
        std::fs::create_dir_all(&p).unwrap();
        std::fs::write(p.join(MANIFEST), text).unwrap();
        p
    }

    #[test]
    fn orders_by_after_then_id() {
        let d = crate::tests::tempdir::Dir::new();
        folder(&d.0, "zzz", "id zzz\n");
        folder(&d.0, "aaa", "id aaa\nafter zzz\n");
        let (packages, notices) = scan(&d.0);
        assert!(notices.is_empty(), "{notices:?}");
        let ids: Vec<&str> = packages.iter().map(Package::id).collect();
        assert_eq!(ids, ["zzz", "aaa"], "`after` beats id order");
        // Unrelated packages follow their ids, whatever the folders are.
        let d = crate::tests::tempdir::Dir::new();
        folder(&d.0, "bbb", "id bbb\n");
        folder(&d.0, "aaa", "id aaa\n");
        let (packages, _) = scan(&d.0);
        let ids: Vec<&str> = packages.iter().map(Package::id).collect();
        assert_eq!(ids, ["aaa", "bbb"]);
    }

    #[test]
    fn an_id_that_differs_from_its_folder_is_reported() {
        let d = crate::tests::tempdir::Dir::new();
        folder(&d.0, "the-folder", "id other-name\n");
        let (packages, notices) = scan(&d.0);
        assert_eq!(packages[0].id(), "other-name", "the id is the identity");
        assert!(notices.iter().any(|n| matches!(
            n,
            Notice::PackageIdMismatch { id, folder, .. }
                if id == "other-name" && folder == "the-folder"
        )));
        // The same folder under the id's name says nothing.
        let d = crate::tests::tempdir::Dir::new();
        folder(&d.0, "other-name", "id other-name\n");
        assert!(scan(&d.0).1.is_empty());
    }

    #[test]
    fn differing_names_the_mods() {
        let a = [("aaa", 1u64), ("bbb", 2), ("_local", 3)];
        let mut b = a;
        b[1].1 = 9;
        assert_eq!(differing(&a, &b), ["bbb"]);
        assert_eq!(differing(&a, &[("aaa", 1)]), ["_local", "bbb"]);
        assert!(differing(&a, &a).is_empty());
    }

    #[test]
    fn a_cycle_is_reported_and_broken_by_id() {
        let d = crate::tests::tempdir::Dir::new();
        folder(&d.0, "one", "id one\nafter two\n");
        folder(&d.0, "two", "id two\nafter one\n");
        let (packages, notices) = scan(&d.0);
        let ids: Vec<&str> = packages.iter().map(Package::id).collect();
        assert_eq!(ids, ["one", "two"], "still deterministic");
        assert!(
            notices
                .iter()
                .any(|n| matches!(n, Notice::PackageOrderCycle { ids } if ids == &["one", "two"]))
        );
    }

    #[test]
    fn broken_duplicate_and_unmet_packages_are_left_out() {
        let d = crate::tests::tempdir::Dir::new();
        folder(&d.0, "broken", "id Broken\n");
        folder(&d.0, "a-dup", "id dup\nname first\n");
        folder(&d.0, "b-dup", "id dup\nname second\n");
        folder(&d.0, "needy", "id needy\nrequires not-here\n");
        folder(&d.0, "fine", "id fine\n");
        let (packages, notices) = scan(&d.0);
        let ids: Vec<&str> = packages.iter().map(Package::id).collect();
        assert_eq!(
            ids,
            ["dup", "fine"],
            "only the readable, satisfied ones load"
        );
        assert_eq!(
            packages[0].manifest.name, "first",
            "the first folder by name is the one that loads"
        );
        assert!(notices
            .iter()
            .any(|n| matches!(n, Notice::PackageBroken { line: 0, message, .. } if message.contains("must start"))));
        assert!(notices.iter().any(|n| matches!(
            n,
            Notice::PackageDuplicateId { id, dirs } if id == "dup" && dirs.len() == 2
        )));
        assert!(notices.iter().any(|n| matches!(
            n,
            Notice::PackageMissingRequires { id, missing } if id == "needy" && missing == &["not-here"]
        )));
    }

    #[test]
    fn the_old_manifest_name_still_loads() {
        let d = crate::tests::tempdir::Dir::new();
        for (dir, file, text) in [
            ("old", OLD_MANIFEST, "id old\n"),
            // Both, as an addon that loads in older versions too has.
            ("both", MANIFEST, "id both\nname New\n"),
            ("both", OLD_MANIFEST, "id both\nname Old\n"),
        ] {
            std::fs::create_dir_all(d.0.join(dir)).unwrap();
            std::fs::write(d.0.join(dir).join(file), text).unwrap();
        }
        let (packages, notices) = scan(&d.0);
        let names: Vec<&str> = packages.iter().map(|p| p.manifest.name.as_str()).collect();
        assert_eq!(names, ["New", "old"], "the new name is the one read");
        assert!(notices.is_empty(), "{notices:?}");
        // A problem names the file it is in.
        std::fs::write(d.0.join("old").join(OLD_MANIFEST), "id old\nspeed 1\n").unwrap();
        assert!(scan(&d.0).1[0].describe().contains("mod.txt, line 2"));
    }

    #[test]
    fn an_addon_turned_off_takes_what_needs_it_with_it() {
        let d = crate::tests::tempdir::Dir::new();
        folder(&d.0, "base", "id base\n");
        folder(&d.0, "middle", "id middle\nrequires base\n");
        folder(&d.0, "top", "id top\nrequires middle\n");
        folder(&d.0, "alone", "id alone\nafter base\n");
        let ids =
            |list: &[Package]| -> Vec<String> { list.iter().map(|p| p.id().to_string()).collect() };
        let mut profile = Profile::default();
        let found = super::scan(&d.0, &profile);
        assert_eq!(ids(&found.packages), ["base", "alone", "middle", "top"]);
        assert!(found.notices.is_empty());

        profile.set("base", false);
        let found = super::scan(&d.0, &profile);
        assert_eq!(ids(&found.packages), ["alone"], "`after` needs nothing");
        assert_eq!(ids(&found.off), ["base"]);
        let said: Vec<(&str, &[String])> = found
            .notices
            .iter()
            .filter_map(|n| match n {
                Notice::PackageRequiresInactive { id, inactive } => {
                    Some((id.as_str(), inactive.as_slice()))
                }
                _ => None,
            })
            .collect();
        assert_eq!(
            said,
            [
                ("middle", &["base".to_string()][..]),
                ("top", &["middle".to_string()][..])
            ]
        );

        profile.set("base", true);
        assert_eq!(super::scan(&d.0, &profile).packages.len(), 4);
    }

    #[test]
    fn cosmetic_but_holding_records_is_reported() {
        let d = crate::tests::tempdir::Dir::new();
        let p = folder(&d.0, "sneaky", "id sneaky\n");
        std::fs::create_dir_all(p.join("records")).unwrap();
        std::fs::write(p.join("records/one.txt"), "record abl.x\n").unwrap();
        let (packages, notices) = scan(&d.0);
        assert_eq!(packages.len(), 1);
        assert!(
            notices
                .iter()
                .any(|n| matches!(n, Notice::PackageCosmeticButSim { id } if id == "sneaky"))
        );
        // Saying so is enough.
        std::fs::write(p.join(MANIFEST), "id sneaky\naffects sim\n").unwrap();
        let (_, notices) = scan(&d.0);
        assert!(
            !notices
                .iter()
                .any(|n| matches!(n, Notice::PackageCosmeticButSim { .. }))
        );
    }

    #[test]
    fn parses_ui_menus_bracket_and_bare_lists() {
        let bracketed = "\
id dps-meter
name DPS Meter
ui_menus = [\"ui/dps_meter.menu.txt\", \"ui/dps_settings.menu.txt\"]
";
        let m = parse(bracketed).expect("bracketed ui_menus");
        assert_eq!(
            m.ui_menus,
            ["ui/dps_meter.menu.txt", "ui/dps_settings.menu.txt"]
        );

        let tight = "id tight\nui_menus=[\"ui/a.menu.txt\", \"ui/a.menu.txt\"]\n";
        let m = parse(tight).expect("tight ui_menus");
        assert_eq!(m.ui_menus, ["ui/a.menu.txt"]);

        let empty = "id empty\nui_menus = []\n";
        let m = parse(empty).expect("empty ui_menus");
        assert!(m.ui_menus.is_empty());

        let bare = "id bare\nui_menus ui/one.menu.txt, ui/two.menu.txt\n";
        let m = parse(bare).expect("bare ui_menus");
        assert_eq!(m.ui_menus, ["ui/one.menu.txt", "ui/two.menu.txt"]);

        let legacy = "id legacy\nname Legacy Mod\n";
        let m = parse(legacy).expect("legacy manifest without ui_menus");
        assert!(m.ui_menus.is_empty());

        let unclosed = parse("id broken\nui_menus = [\"ui/dps_meter.menu.txt\"\n")
            .expect_err("unclosed bracket must fail");
        assert!(unclosed.to_string().contains("closing `]`"));

        let traversal = parse("id bad\nui_menus = [\"../secret.menu.txt\"]\n")
            .expect_err("traversal must fail");
        assert!(traversal.to_string().contains(".."));

        let abs =
            parse("id bad\nui_menus = [\"/etc/passwd\"]\n").expect_err("absolute path must fail");
        assert!(abs.to_string().contains("relative"));

        let slashes = parse("id win\nui_menus = [\"ui\\\\win.menu.txt\"]\n").expect("slashes");
        assert_eq!(slashes.ui_menus, ["ui/win.menu.txt"]);
    }
}
