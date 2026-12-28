//! The clips a demo plays, found by name: a preset may name a clip with
//! `find:<text>` instead of a path or a hash, and the search runs over the
//! install's own file names from a hash dictionary.
//!
//! A path inside the archives is only a hash until a dictionary names it, so
//! a clip a demo wants cannot be written down without one. A search is the
//! next best thing: it names the animation (`ps_stand_reference`,
//! `mv_walk_fwd`) and the install says where that file is, which survives a
//! patch that moves it. A value may hold several searches, the first the
//! install answers winning, so one preset covers the names a patch renames.
//!
//! The dictionary is the file `tor ls --names` takes: one path a line, or the
//! community's `ph#sh#path#crc`. `OPENHERO_NAMES` or the preset's `names`
//! key points at one; without either, the usual names a dictionary is saved
//! under are tried ([`DICTIONARIES`]).

use std::path::{Path, PathBuf};

use fmt_swtor::gr2;
use fmt_swtor::jba::{self, Jba};
use fmt_swtor::math::Quat;
use tor_vfs::Install;

/// The prefix that makes a clip value a search rather than a path or hash.
pub const FIND: &str = "find:";

/// Where a run looks for a dictionary when neither `OPENHERO_NAMES` nor the
/// preset's `names` key names one, in the order it tries them.
pub const DICTIONARIES: [&str; 4] = [
    "dict.txt",
    "hashes.txt",
    "tor-artifacts/dict.txt",
    "tor-artifacts/hashes.txt",
];

/// The humanoid skeleton the viewer's bodies stand on unless another is
/// named: the mannequin's own, and the one a clip's bones are checked
/// against.
pub const SKELETON: &str = "/resources/art/dynamic/spec/bmanew_skeleton.gr2";

/// What counts as a loop: the clip's last frame within 3 degrees and 3 cm of
/// its first. Both are reported whatever the verdict, so a near miss can be
/// judged rather than trusted.
pub const LOOP_TURN_DEGREES: f32 = 3.0;
pub const LOOP_MOVE_UNITS: f32 = 30.0;

/// What to do when a `find:` value cannot be answered, said the same way by
/// the viewer and `tor probe`.
pub const HINT: &str = "set `names <path>` in the demo's preset (or OPENHERO_NAMES) to the hash dictionary `--names` takes, or set the value to a clip's path or 16-hex hash (`tor ls <text> --names dict.txt` lists candidates)";

/// The dictionary a run searches: the one it names, else the first of the
/// usual files that exists.
pub fn dictionary(chosen: Option<&str>) -> Option<PathBuf> {
    named(chosen).or_else(|| {
        DICTIONARIES
            .iter()
            .map(PathBuf::from)
            .find(|path| path.is_file())
    })
}

/// A dictionary the run named, if it named a non-empty one.
fn named(chosen: Option<&str>) -> Option<PathBuf> {
    chosen
        .map(str::trim)
        .filter(|path| !path.is_empty())
        .map(PathBuf::from)
}

/// Whether a clip value asks for a search rather than naming a file.
pub fn searches(value: &str) -> bool {
    value.trim().starts_with(FIND)
}

/// A value's searches, in the order it lists them. A value that starts with
/// `find:` holds one or more (spaces separate them, and a `find:` on each is
/// allowed); anything else is a literal path or hash, spaces and all.
pub fn queries(value: &str) -> Vec<&str> {
    let value = value.trim();
    if !searches(value) {
        return Vec::new();
    }
    value
        .split_whitespace()
        .map(|word| word.strip_prefix(FIND).unwrap_or(word))
        .filter(|query| !query.is_empty())
        .collect()
}

/// Resolves a run's clip values, in their order: a `find:` value becomes the
/// first of its searches the install answers, and a literal value comes back
/// unchanged. A search nothing answers is an error naming every query it
/// tried, with [`HINT`] to say what to do about it.
pub fn resolve(
    values: &[&str],
    mut find: impl FnMut(&str) -> Option<String>,
) -> Vec<Result<String, String>> {
    values
        .iter()
        .map(|value| {
            let queries = queries(value);
            if queries.is_empty() {
                return if searches(value) {
                    Err(format!("`find:` names nothing; {HINT}"))
                } else {
                    Ok((*value).to_string())
                };
            }
            for query in &queries {
                if let Some(path) = find(query) {
                    return Ok(path);
                }
            }
            Err(format!(
                "no named .jba holds {}; {HINT}",
                queries
                    .iter()
                    .map(|query| format!("`{query}`"))
                    .collect::<Vec<_>>()
                    .join(" or ")
            ))
        })
        .collect()
}

/// Every clip path the install's own animation lists name, one per line,
/// keeping only the paths the install has. The game hashes a file's path
/// and keeps only the hash, so a clip cannot be found by name without
/// these lists or an outside dictionary (see [`fmt_swtor::amx`]). On a 2026
/// install this names 18,635 clips.
///
/// Every file is asked for its first four bytes, which the install
/// remembers between runs, and only the animation lists are read whole.
pub fn game_clip_names(install: &Install) -> String {
    if let Some(cached) = install.load_clip_names_cache() {
        return cached;
    }
    let mut anim_hashes: Vec<(u16, u64, u64)> = install
        .iter()
        .filter(|(_, l)| {
            install
                .archive_path(l.archive)
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.to_ascii_lowercase().contains("anim"))
        })
        .map(|(h, l)| (l.archive, l.entry.offset, *h))
        .collect();
    let hashes: Vec<u64> = if anim_hashes.is_empty() {
        install.sweep_order()
    } else {
        anim_hashes.sort_unstable();
        anim_hashes.into_iter().map(|(_, _, h)| h).collect()
    };
    let mut paths = std::collections::BTreeSet::new();
    for hash in hashes {
        let is_list = matches!(
            install.read_hash_prefix(hash, 4),
            Some(Ok(magic)) if magic.as_ref() == fmt_swtor::amx::MAGIC
        );
        if !is_list {
            continue;
        }
        let Some(Ok(bytes)) = install.read_hash(hash) else {
            continue;
        };
        let Ok(list) = fmt_swtor::amx::clips(&bytes) else {
            continue;
        };
        for clip in list {
            let path = clip.path();
            if install.locate(&path).is_some() {
                paths.insert(path);
            }
        }
    }
    let mut out = String::new();
    for path in paths {
        out.push_str(&path);
        out.push('\n');
    }
    install.save_kinds();
    install.save_clip_names_cache(&out);
    out
}

/// Loads the install's own clip names ([`game_clip_names`]) and says how
/// many it named. Used when no dictionary file is given or found.
pub fn load_game_names(install: &mut Install) -> usize {
    let text = game_clip_names(install);
    install.load_names(&text)
}

/// An install with a dictionary's names loaded: what a search runs over.
pub struct Names {
    install: Install,
}

impl Names {
    /// The install with its own clip names loaded, for a run that names no
    /// dictionary and finds none of the usual files. It is an error only
    /// when the install's animation lists name no clip at all.
    pub fn from_game() -> Result<Self, String> {
        let root = Install::find().ok_or("no game install found; set OPENHERO_GAME_DIR")?;
        let mut install = Install::open(&root).map_err(|error| error.to_string())?;
        if load_game_names(&mut install) == 0 {
            return Err("the install's animation lists name no clip".to_string());
        }
        Ok(Self { install })
    }

    /// Reads `dictionary` and loads it into the install. The dictionary is
    /// read first, so a wrong `names` path is the error said, rather than the
    /// install it would have been searched in. An empty dictionary is an
    /// error too, rather than an install that answers nothing.
    pub fn open(dictionary: &Path) -> Result<Self, String> {
        let text = std::fs::read_to_string(dictionary)
            .map_err(|error| format!("{}: {error}", dictionary.display()))?;
        let root = Install::find().ok_or("no game install found; set OPENHERO_GAME_DIR")?;
        let mut install = Install::open(&root).map_err(|error| error.to_string())?;
        load_text(&mut install, dictionary, &text)?;
        Ok(Self { install })
    }

    /// The best named `.jba` holding `query`.
    pub fn find(&self, query: &str) -> Option<String> {
        find_named(&self.install, query)
    }
}

/// Loads a dictionary into an install that is already open, which is what a
/// one-shot command does rather than opening the install twice.
pub fn load(install: &mut Install, dictionary: &Path) -> Result<(), String> {
    let text = std::fs::read_to_string(dictionary)
        .map_err(|error| format!("{}: {error}", dictionary.display()))?;
    load_text(install, dictionary, &text)
}

/// [`load`] with the file already read.
fn load_text(install: &mut Install, dictionary: &Path, text: &str) -> Result<(), String> {
    if install.load_names(text) == 0 {
        return Err(format!("{}: no file names", dictionary.display()));
    }
    Ok(())
}

/// The best named path for `query`, in an install whose names are loaded.
pub fn find_named(install: &Install, query: &str) -> Option<String> {
    let names = install.iter().filter_map(|(hash, _)| install.name(*hash));
    choose(names, query).map(str::to_string)
}

/// Where a clip's bone names came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NameSource {
    /// The clip stores them itself; the 32-bit client's files do.
    Stored,
    /// An `.mph` animation network in the clip's folder names its tracks.
    Network,
    /// Neither does, so the skeleton's own order fills the slots and which
    /// bone is which cannot be confirmed.
    Skeleton,
}

/// A resolved clip, measured: its length and rate, how much of the humanoid
/// skeleton it drives, and whether its last frame returns to its first. This
/// is what settles a guessed animation name without opening the viewer.
#[derive(Debug, Clone, PartialEq)]
pub struct Check {
    /// The clip that was read: a path or a 16-hex hash.
    pub clip: String,
    pub skeleton: String,
    pub length: f32,
    pub fps: f32,
    pub frames: usize,
    /// Every bone the clip holds.
    pub clip_bones: usize,
    /// Where the bones' names came from.
    pub names: NameSource,
    /// The skeleton's bones the clip drives by name.
    pub keyed_bones: usize,
    pub skeleton_bones: usize,
    /// The largest turn and movement between the clip's first and last
    /// frame, in degrees and clip units (a thousandth of the skeleton's
    /// metre).
    pub loop_turn_degrees: f32,
    pub loop_move_units: f32,
    pub loops: bool,
}

impl Check {
    /// Whether the clip drives none of the skeleton's bones: then it is not a
    /// humanoid clip, whatever its name says, and the bodies will not move.
    pub fn drives_nothing(&self) -> bool {
        self.keyed_bones == 0
    }

    /// The report's lines, for a terminal.
    pub fn lines(&self) -> Vec<String> {
        let mut lines = vec![format!(
            "{}: {:.2} s at {} fps, {} frames",
            self.clip, self.length, self.fps, self.frames
        )];
        lines.push(format!(
            "  bones: {} in the clip; {} of the humanoid skeleton's {} are driven by name",
            self.clip_bones, self.keyed_bones, self.skeleton_bones
        ));
        match self.names {
            NameSource::Stored => {}
            NameSource::Network => lines.push(
                "  the clip stores no bone names; its folder's anim_library.mph names its tracks"
                    .to_string(),
            ),
            NameSource::Skeleton => lines.push(
                "  neither the clip nor a network in its folder names its bones, so these are \
                 the skeleton's own order: its bones match the clip's offsets, but which clip \
                 bone is which may be wrong"
                    .to_string(),
            ),
        }
        if self.drives_nothing() {
            lines.push(
                "  on the skeleton: none of its bones is driven, so this clip does not \
                 move the viewer's bodies (is it a humanoid clip?)"
                    .to_string(),
            );
        }
        lines.push(format!(
            "  loop: last frame within {:.1} deg and {:.1} units of the first ({LOOP_TURN_DEGREES} deg and {LOOP_MOVE_UNITS} units count as a loop): {}",
            self.loop_turn_degrees,
            self.loop_move_units,
            if self.loops { "loops" } else { "does not loop" }
        ));
        lines
    }
}

/// Reads a clip and the skeleton it should play on, and measures it: the two
/// numbers that say whether a name guessed for a demo is the clip that was
/// meant.
pub fn inspect(install: &Install, clip_spec: &str, skeleton_spec: &str) -> Result<Check, String> {
    let bytes = read_spec(install, clip_spec)?;
    let bytes = readable_clip(bytes, clip_spec, clips_32bit_folder().as_deref())?;
    let mut clip = jba::read(&bytes).map_err(|error| format!("{clip_spec}: {error}"))?;
    let mut source = if clip.bones.iter().all(|bone| bone.name.is_some()) {
        NameSource::Stored
    } else {
        NameSource::Skeleton
    };
    let bytes = read_spec(install, skeleton_spec)?;
    let skeleton = gr2::read(&bytes).map_err(|error| format!("{skeleton_spec}: {error}"))?;
    let skeleton_names: Vec<String> = skeleton
        .skeleton
        .iter()
        .map(|bone| bone.name.clone())
        .collect();
    // A 64-bit clip names none of its bones. Its folder's network does, and
    // is preferred; the skeleton's own order is only the last resort.
    if source != NameSource::Stored
        && let Some(network) = network_names(install, clip_spec)
    {
        let borrowed: Vec<&str> = network.iter().map(String::as_str).collect();
        clip.name_bones(&borrowed);
        source = NameSource::Network;
    }
    let names: Vec<&str> = skeleton_names.iter().map(String::as_str).collect();
    let (loop_turn_degrees, loop_move_units) = loop_gap(&clip);
    Ok(Check {
        clip: clip_spec.to_string(),
        skeleton: skeleton_spec.to_string(),
        length: clip.length,
        fps: clip.fps,
        frames: clip.frames,
        clip_bones: clip.bones.len(),
        names: source,
        keyed_bones: keyed(&clip, &names),
        skeleton_bones: names.len(),
        loop_turn_degrees,
        loop_move_units,
        loops: loops(loop_turn_degrees, loop_move_units),
    })
}

/// A file from the install by path or 16-hex hash, as every `tor` command
/// reads one.
/// The variable naming a folder of the old 32-bit client's clips.
///
/// The live game's clips are in the 64-bit client's format (`JAWB`, since
/// game update 7.2.1 in 2023), which `fmt_swtor::jba::read_jawb` decodes. A
/// file that reader cannot read is still answered from a folder of the old
/// 32-bit clips, laid out as the game's own `anim` folder. When this is set,
/// such a clip is read from that folder instead. The folder is kept apart
/// from the game and from the mod folder, so it stands in for a file that
/// does not read, not for a mod.
pub const CLIPS_32BIT_VAR: &str = "OPENHERO_CLIPS_32BIT";

/// Whether a clip file is in the 64-bit client's format.
pub fn is_64bit(clip: &[u8]) -> bool {
    fmt_swtor::jba::is_jawb(clip)
}

/// A clip's file in a folder of 32-bit clips, by its install path
/// (`/resources/anim/humanoid/bfnnew/mv_walk_forward.jba`). The folder may
/// hold the tree from `humanoid` down, from `anim` down, or from
/// `resources` down, and names are matched without regard to case.
pub fn path_in_32bit_folder(folder: &Path, install_path: &str) -> Option<PathBuf> {
    let lower = install_path.replace('\\', "/").to_ascii_lowercase();
    let below = lower.trim_start_matches('/');
    let below = below.strip_prefix("resources/").unwrap_or(below);
    let below = below.strip_prefix("anim/").unwrap_or(below);
    let parts: Vec<&str> = below.split('/').filter(|p| !p.is_empty()).collect();
    if parts.is_empty() {
        return None;
    }
    for lead in [&[][..], &["anim"][..], &["resources", "anim"][..]] {
        let mut at = folder.to_path_buf();
        let mut found = true;
        for part in lead.iter().chain(parts.iter()) {
            match child_ignoring_case(&at, part) {
                Some(next) => at = next,
                None => {
                    found = false;
                    break;
                }
            }
        }
        if found && at.is_file() {
            return Some(at);
        }
    }
    None
}

/// `dir/name`, or the entry of `dir` whose name matches `name` apart from
/// case.
fn child_ignoring_case(dir: &Path, name: &str) -> Option<PathBuf> {
    let exact = dir.join(name);
    if exact.exists() {
        return Some(exact);
    }
    std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .find(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .eq_ignore_ascii_case(name)
        })
        .map(|entry| entry.path())
}

/// A clip's bytes ready for the clip reader. A clip the reader can read,
/// in either client's format, is returned as it is. One it cannot read is
/// read from the folder of 32-bit clips, when one is set ([`CLIPS_32BIT_VAR`]);
/// otherwise the error says what to set.
pub fn readable_clip(
    install_bytes: Vec<u8>,
    spec: &str,
    folder: Option<&Path>,
) -> Result<Vec<u8>, String> {
    if !is_64bit(&install_bytes) || jba::read(&install_bytes).is_ok() {
        return Ok(install_bytes);
    }
    let Some(folder) = folder else {
        return Err(format!(
            "{spec}: the install has this clip in a format the reader cannot read; set \
             {CLIPS_32BIT_VAR} (or `clips_32bit` in a preset) to a folder of the old 32-bit clips"
        ));
    };
    let file = path_in_32bit_folder(folder, spec).ok_or_else(|| {
        format!(
            "{spec}: the install's copy does not read, and {} has no 32-bit copy",
            folder.display()
        )
    })?;
    std::fs::read(&file).map_err(|error| format!("{}: {error}", file.display()))
}

/// The bone names a clip's own folder gives it, from that folder's
/// animation network (`anim_library.mph`).
///
/// The 64-bit client's clips store no names: their keys are numbered tracks,
/// and the network is where the game keeps the order the tracks are in. The
/// path has to be the clip's own install path, because the network sits
/// beside it; a hash has no folder to look in.
pub fn network_names(install: &Install, clip_path: &str) -> Option<Vec<String>> {
    let path = clip_path.trim();
    let (folder, file) = path.rsplit_once('/')?;
    if !path.starts_with('/') || file.is_empty() {
        return None;
    }
    library(install, folder)?
        .bones_for(file)
        .map(<[String]>::to_vec)
}

/// What was read from one install, by name, and `None` where it has no such
/// file. Another install starts over, because its files differ.
struct ReadOnce<T> {
    root: std::path::PathBuf,
    held: std::collections::HashMap<String, Option<std::sync::Arc<T>>>,
}

type ReadOnceCache<T> = std::sync::Mutex<Option<ReadOnce<T>>>;

/// What the cache holds under `name` for this install. `None` when it was not
/// read yet.
fn read_before<T>(
    cache: &ReadOnceCache<T>,
    install: &Install,
    name: &str,
) -> Option<Option<std::sync::Arc<T>>> {
    let cache = cache.lock().ok()?;
    let read = cache.as_ref().filter(|read| read.root == install.root)?;
    read.held.get(name).cloned()
}

fn remember_read<T>(
    cache: &ReadOnceCache<T>,
    install: &Install,
    name: String,
    found: Option<std::sync::Arc<T>>,
) {
    let Ok(mut cache) = cache.lock() else {
        return;
    };
    if cache.as_ref().is_none_or(|read| read.root != install.root) {
        *cache = Some(ReadOnce {
            root: install.root.clone(),
            held: Default::default(),
        });
    }
    if let Some(read) = cache.as_mut() {
        read.held.insert(name, found);
    }
}

/// Every folder's library as read.
static LIBRARY_CACHE: ReadOnceCache<fmt_swtor::mph::Network> = std::sync::Mutex::new(None);

/// A folder's clip library (`<folder>/anim_library.mph`), read once and kept.
/// `folder` is an install path with no slash at the end, such as
/// `/resources/anim/droid/astromech`.
///
/// Every clip of a folder shares the folder's library, and reading and
/// parsing it took about 83 ms. Without this cache, a body entering combat
/// read it again for each of its 45 or so combat clips.
pub fn library(install: &Install, folder: &str) -> Option<std::sync::Arc<fmt_swtor::mph::Network>> {
    let folder = folder.trim_end_matches('/');
    if let Some(found) = read_before(&LIBRARY_CACHE, install, folder) {
        return found;
    }
    let read = match install.read(&format!("{folder}/anim_library.mph")) {
        Some(Ok(bytes)) => fmt_swtor::mph::read(&bytes).ok().map(std::sync::Arc::new),
        _ => prefix_networks(install, folder).map(std::sync::Arc::new),
    };
    remember_read(&LIBRARY_CACHE, install, folder.to_string(), read.clone());
    read
}

/// Evaluates a runtime `.mph` blend-tree state in `folder`'s animation network
/// library using the supplied control-parameter lookup and random-switch picker.
pub fn evaluate_state_blend_tree(
    install: &Install,
    folder: &str,
    state: &str,
    inputs: &dyn Fn(&str) -> Option<f32>,
    pick: &mut dyn FnMut(&[f32]) -> usize,
) -> Option<fmt_swtor::mph::BlendTreeEval> {
    library(install, folder)?
        .evaluate_blend_tree(state, inputs, pick)
        .ok()
}

/// The `AnimNetworkPrefix` a character spec gives each animation folder, for
/// folders that keep no `anim_library.mph` (most animated placeables).
static NETWORK_PREFIXES: std::sync::Mutex<Option<std::collections::HashMap<String, String>>> =
    std::sync::Mutex::new(None);

/// Records that `folder` (an install path) names its networks after
/// `prefix`, as a placeable's spec says (`AnimNetworkPrefix`), and forgets a
/// library read for it before that was known.
pub fn set_network_prefix(folder: &str, prefix: &str) {
    let folder = folder.trim_end_matches('/').to_string();
    let prefix = prefix.trim().to_ascii_lowercase();
    if prefix.is_empty() {
        return;
    }
    let changed = NETWORK_PREFIXES.lock().ok().is_some_and(|mut held| {
        held.get_or_insert_with(Default::default)
            .insert(folder.clone(), prefix.clone())
            .as_deref()
            != Some(prefix.as_str())
    });
    if changed {
        forget_library(&folder);
    }
}

/// The networks a folder with no `anim_library.mph` keeps under its spec's
/// prefix, merged: `<prefix>.mph` (states and idles), `<prefix>_action.mph`
/// (actions, such as the Bounty Hunter transport's `custom_cinematic_01`)
/// and `<prefix>_overlay.mph`. The folder's own name stands in for an
/// unrecorded prefix.
fn prefix_networks(install: &Install, folder: &str) -> Option<fmt_swtor::mph::Network> {
    let recorded = NETWORK_PREFIXES
        .lock()
        .ok()
        .and_then(|held| held.as_ref().and_then(|m| m.get(folder).cloned()));
    let leaf = folder
        .rsplit('/')
        .next()
        .unwrap_or(folder)
        .to_ascii_lowercase();
    let mut merged: Option<fmt_swtor::mph::Network> = None;
    for prefix in recorded.into_iter().chain([leaf]) {
        for suffix in ["", "_action", "_overlay"] {
            let Some(Ok(bytes)) = install.read(&format!("{folder}/{prefix}{suffix}.mph")) else {
                continue;
            };
            let Ok(network) = fmt_swtor::mph::read(&bytes) else {
                continue;
            };
            let all = merged.get_or_insert_with(Default::default);
            for clip in network.clips {
                if !all
                    .clips
                    .iter()
                    .any(|c| c.name.eq_ignore_ascii_case(&clip.name))
                {
                    all.clips.push(clip);
                }
            }
            for (id, rig) in network.rigs {
                all.rigs.entry(id).or_insert(rig);
            }
            all.states.extend(network.states);
            all.control_parameters.extend(network.control_parameters);
        }
        if merged.is_some() {
            break;
        }
    }
    merged
}

/// Drops `folder`'s cached library so the next [`library`] reads it again.
fn forget_library(folder: &str) {
    if let Ok(mut held) = LIBRARY_CACHE.lock()
        && let Some(read) = held.as_mut()
    {
        read.held.remove(folder);
    }
}

/// Each body type's animation folder, from the character specifications
/// (`data/anim/bodies.txt`).
const BODY_FOLDERS: &str = include_str!("../../../data/anim/bodies.txt");

/// Every (body type, folder under `/resources/anim/`) the table lists.
pub fn body_table() -> Vec<(String, String)> {
    BODY_FOLDERS
        .lines()
        .filter(|l| !l.trim_start().starts_with('#'))
        .filter_map(|l| l.split_once(' '))
        .map(|(b, f)| (b.to_string(), f.trim().to_string()))
        .collect()
}

/// The categories a body type's folder is looked for under when the table
/// does not list it, in order.
pub const ANIM_CATEGORIES: &[&str] = &["creature", "droid", "npc", "pet", "humanoid", "placeable"];

/// The character specification (`/resources/art/dynamic/spec/<body_type>.dat`)
/// for a body type, read once and kept.
///
/// The install stores each body type's animation folder (`AnimNetworkFolder`),
/// action tables (`AnimMetadataFqn`), gender, and movement speeds in this file.
pub fn character_spec(
    install: &Install,
    body_type: &str,
) -> Option<std::sync::Arc<fmt_swtor::charspec::CharacterSpec>> {
    static SPECS: ReadOnceCache<fmt_swtor::charspec::CharacterSpec> = std::sync::Mutex::new(None);
    let key = body_type.trim().to_ascii_lowercase();
    if key.is_empty() {
        return None;
    }
    if let Some(found) = read_before(&SPECS, install, &key) {
        return found;
    }
    let mut candidates = vec![format!("/resources/art/dynamic/spec/{key}.dat")];
    if !key.ends_with("new") {
        candidates.push(format!("/resources/art/dynamic/spec/{key}new.dat"));
    }
    let read = candidates.into_iter().find_map(|path| {
        let bytes = install.read(&path)?.ok()?;
        fmt_swtor::charspec::read(&bytes)
            .ok()
            .map(std::sync::Arc::new)
    });
    remember_read(&SPECS, install, key, read.clone());
    read
}

/// The skeleton a body type's own specification names
/// (`/resources/art/dynamic/spec/<body_type>.dyc`), without its ending:
/// `bmnnew` for `assassin`.
pub fn spec_skeleton(install: &Install, body_type: &str) -> Option<String> {
    let path = format!(
        "/resources/art/dynamic/spec/{}.dyc",
        body_type.trim().to_ascii_lowercase()
    );
    let bytes = install.read(&path)?.ok()?;
    let named = fmt_swtor::rules::DynamicCharacterSpec::parse(&bytes)
        .skeleton?
        .to_ascii_lowercase();
    named.strip_suffix("_skeleton.gr2").map(str::to_string)
}

/// The folder that holds a body type's clips, such as
/// `/resources/anim/droid/battle` for `battledroid`.
///
/// The body type's character specification (`/resources/art/dynamic/spec/<body_type>.dat`)
/// is read dynamically first. When the spec is missing or lacks a folder with a
/// clip library, the static fallback table ([`BODY_FOLDERS`]) and category list
/// ([`ANIM_CATEGORIES`]) are tried in order. A folder counts only when its
/// clip library is in the install.
pub fn body_folder(install: &Install, body_type: &str) -> Option<String> {
    let body_type = body_type.trim().to_ascii_lowercase();
    if let Some(folder) = BODY_FOLDER_OVERRIDES
        .lock()
        .ok()
        .and_then(|held| held.as_ref().and_then(|m| m.get(&body_type).cloned()))
    {
        return Some(folder);
    }
    let from_spec = character_spec(install, &body_type).and_then(|s| s.anim_folder_path());
    let listed = BODY_FOLDERS
        .lines()
        .filter(|l| !l.trim_start().starts_with('#'))
        .filter_map(|l| l.split_once(' '))
        .find(|(b, _)| *b == body_type)
        .map(|(_, f)| format!("/resources/anim/{}", f.trim()));
    let guesses = ANIM_CATEGORIES
        .iter()
        .map(|c| format!("/resources/anim/{c}/{body_type}"));
    let found = from_spec
        .into_iter()
        .chain(listed)
        .chain(guesses)
        .find(|folder| library(install, folder).is_some());
    // A boss whose own folder has no library (`banthaboss`, `catboss`)
    // plays its base creature's clips, which name the same bones.
    found.or_else(|| {
        let base = body_type.strip_suffix("boss").filter(|b| !b.is_empty())?;
        body_folder(install, base)
    })
}

/// What an action of a body's action table (`anim/<kind>/am_<folder>.xml`)
/// sets: each control parameter, the value it goes to and how fast (per
/// second). The Knight's dropship's `RampDown` sets `Ramp` to 1 at 0.4 a
/// second; the network blends the folder's `ad_ramp` pose in by it.
pub fn action_controls(install: &Install, folder: &str, action: &str) -> Vec<(String, f32, f32)> {
    let folder = folder.trim_end_matches('/');
    let Some((parent, leaf)) = folder.rsplit_once('/') else {
        return vec![];
    };
    let path = format!("{parent}/am_{leaf}.xml");
    let Some(Ok(bytes)) = install.read(&path) else {
        return vec![];
    };
    let text = String::from_utf8_lossy(&bytes);
    let head = format!("<action name=\"{action}\"");
    let Some(at) = text.find(&head) else {
        return vec![];
    };
    let body = &text[at..];
    let body = &body[..body.find("</action>").unwrap_or(body.len())];
    let attr = |tag: &str, name: &str| -> Option<String> {
        let key = format!("{name}=\"");
        let from = tag.find(&key)? + key.len();
        Some(tag[from..from + tag[from..].find('"')?].to_string())
    };
    body.split("<cp ")
        .skip(1)
        .filter_map(|tag| {
            let tag = &tag[..tag.find("/>").unwrap_or(tag.len())];
            let name = attr(tag, "name")?;
            let value = attr(tag, "value")?.trim().parse().ok()?;
            let speed = attr(tag, "speed")
                .and_then(|s| s.trim().parse().ok())
                .unwrap_or(1000.0);
            Some((name, value, speed))
        })
        .collect()
}

/// Clip folders a body type takes from its character spec rather than from
/// its name: a placeable whose own folder holds no clips plays the network
/// its spec's `AnimNetworkPrefix` names (the Bounty Hunter's transport,
/// `neuheavyutilityship`, flies on the `repdropship` clips).
static BODY_FOLDER_OVERRIDES: std::sync::Mutex<Option<std::collections::HashMap<String, String>>> =
    std::sync::Mutex::new(None);

/// Makes `body_type` play the clips of `folder` (an install path).
pub fn set_body_folder(body_type: &str, folder: &str) {
    if let Ok(mut held) = BODY_FOLDER_OVERRIDES.lock() {
        held.get_or_insert_with(Default::default).insert(
            body_type.trim().to_ascii_lowercase(),
            folder.trim_end_matches('/').to_string(),
        );
    }
}

/// The order a clip name is matched in a folder's library: the name itself,
/// then a name ending in `_<wanted>` (the astromech's idle is
/// `astro_dl_idle` where the acklay's is `dl_idle`), then any name holding
/// it. Within each step the shortest name comes first.
pub fn library_matches<'a>(names: &'a [String], wanted: &str) -> Vec<&'a str> {
    let wanted = wanted.trim().to_ascii_lowercase();
    let wanted = wanted.strip_suffix(".jba").unwrap_or(&wanted).to_string();
    let suffix = format!("_{wanted}");
    let mut steps: [Vec<&str>; 3] = [vec![], vec![], vec![]];
    for name in names {
        let lower = name.to_ascii_lowercase();
        let bare = lower.strip_suffix(".jba").unwrap_or(&lower);
        let step = if bare == wanted {
            0
        } else if bare.ends_with(&suffix) {
            1
        } else if bare.contains(&wanted) {
            2
        } else {
            continue;
        };
        steps[step].push(name.as_str());
    }
    steps
        .into_iter()
        .flat_map(|mut v| {
            v.sort_by_key(|n| (n.len(), n.to_string()));
            v
        })
        .collect()
}

/// A clip of `folder` by name, as an install path, from the folder's own
/// library ([`library_matches`]). Only a clip file that is in the install
/// counts: a library can name clips the install leaves out.
pub fn library_clip(install: &Install, folder: &str, wanted: &str) -> Option<String> {
    let network = library(install, folder)?;
    let names: Vec<String> = network.clips.iter().map(|c| c.name.clone()).collect();
    library_matches(&names, wanted)
        .into_iter()
        .find_map(|name| {
            let file = if name.ends_with(".jba") {
                name.to_string()
            } else {
                format!("{name}.jba")
            };
            let path = format!("{}/{file}", folder.trim_end_matches('/'));
            install.locate(&path).is_some().then_some(path)
        })
}

/// The bare names of every clip a folder's library names.
pub fn library_clip_names(install: &Install, folder: &str) -> Vec<String> {
    library(install, folder)
        .map(|n| {
            n.clips
                .iter()
                .map(|c| c.name.trim_end_matches(".jba").to_string())
                .collect()
        })
        .unwrap_or_default()
}

/// The idle names tried for a body, in order. Humanoids have
/// `cc_stand_idle_1`; creatures and droids name theirs `dl_idle`,
/// `astro_dl_idle` or `probe_dl_idle`; `ex_idle_1` is the fidget every
/// folder has.
pub const IDLE_NAMES: &[&str] = &["cc_stand_idle_1", "dl_idle", "ex_idle_1", "idle"];

/// [`network_names`] for a caller that holds only a path: it finds and opens
/// the install itself.
pub fn network_names_for_spec(clip_path: &str) -> Option<Vec<String>> {
    let root = Install::find()?;
    let install = Install::open(&root).ok()?;
    network_names(&install, clip_path)
}

/// The folder of 32-bit clips the environment names, if any.
pub fn clips_32bit_folder() -> Option<PathBuf> {
    std::env::var_os(CLIPS_32BIT_VAR)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

pub fn read_spec(install: &Install, spec: &str) -> Result<Vec<u8>, String> {
    // A path goes through `game_path`, so `resources/art/x.gr2` finds the
    // file the archive files under `/resources/art/x.gr2`.
    let hash = (spec.len() == 16)
        .then(|| u64::from_str_radix(spec, 16).ok())
        .flatten()
        .unwrap_or_else(|| tor_vfs::hash::file_hash(&tor_vfs::hash::game_path(spec)));
    match install.read_hash(hash) {
        Some(Ok(bytes)) => Ok(bytes.to_vec()),
        Some(Err(error)) => Err(format!("{spec}: {error}")),
        None => Err(format!("{spec}: not in the install")),
    }
}

/// How many of the skeleton's bones the clip drives, by name. A clip that
/// does not name its bones (the 64-bit client's) takes them from the
/// skeleton's order first, as the viewer does.
pub fn keyed(clip: &Jba, skeleton: &[&str]) -> usize {
    let named: Vec<&str> = clip
        .bones
        .iter()
        .enumerate()
        .filter_map(|(i, bone)| bone.name.as_deref().or_else(|| skeleton.get(i).copied()))
        .collect();
    skeleton.iter().filter(|bone| named.contains(bone)).count()
}

/// The largest turn and movement between a clip's first and last frame, in
/// degrees and clip units: a loop ends where it started.
pub fn loop_gap(clip: &Jba) -> (f32, f32) {
    let first = clip.pose_at(0.0);
    let last = clip.pose_at(clip.length);
    first
        .iter()
        .zip(&last)
        .fold((0.0f32, 0.0f32), |(turn, moved), ((a, at), (b, bt))| {
            (
                turn.max(turn_between(*a, *b)),
                moved.max((*at - *bt).length()),
            )
        })
}

/// Whether a first-to-last-frame gap counts as a loop, by the thresholds
/// above.
pub fn loops(turn_degrees: f32, move_units: f32) -> bool {
    turn_degrees <= LOOP_TURN_DEGREES && move_units <= LOOP_MOVE_UNITS
}

/// The angle between two turns, in degrees, whichever way each is written.
fn turn_between(a: Quat, b: Quat) -> f32 {
    (2.0 * a.dot(b).abs().min(1.0).acos()).to_degrees()
}

/// Picks the named path a search means: a `.jba` whose path holds `query`
/// (in any case), humanoid ones first because the viewer's bodies stand on
/// that skeleton, then the shortest path, then the first by name, so the
/// same install always answers the same way whatever order it is walked in.
pub fn choose<'a>(names: impl Iterator<Item = &'a str>, query: &str) -> Option<&'a str> {
    let query = query.trim();
    if query.is_empty() {
        return None;
    }
    names
        .filter(|name| holds(name, ".jba") && holds(name, query))
        .min_by(|a, b| rank(a).cmp(&rank(b)).then_with(|| a.cmp(b)))
}

/// [`choose`] over a list held as one text (one path a line) with its
/// ASCII-lowercase copy beside it: the query is found by one substring
/// search of the copy instead of a case-folding scan of every line, which
/// over the run's whole clip list cost a frame several milliseconds a
/// search. The answer is the same as [`choose`]'s over `text.lines()`.
pub fn choose_in<'a>(text: &'a str, lower: &str, query: &str) -> Option<&'a str> {
    let query = query.trim();
    if query.is_empty() {
        return None;
    }
    if text.len() != lower.len() {
        return choose(text.lines(), query);
    }
    let wanted = query.to_ascii_lowercase();
    let mut best: Option<&'a str> = None;
    let mut from = 0;
    while let Some(found) = lower[from..].find(&wanted) {
        let at = from + found;
        let start = lower[..at].rfind('\n').map_or(0, |p| p + 1);
        let end = lower[at..].find('\n').map_or(lower.len(), |p| at + p);
        let line = &text[start..end];
        let line = line.strip_suffix('\r').unwrap_or(line);
        if holds(line, ".jba") && holds(line, query) {
            let better = best.is_none_or(|b| {
                rank(line).cmp(&rank(b)).then_with(|| line.cmp(b)) == std::cmp::Ordering::Less
            });
            if better {
                best = Some(line);
            }
        }
        if end >= lower.len() {
            break;
        }
        from = end + 1;
    }
    best
}

/// What a match costs: not humanoid, then the path's length.
fn rank(name: &str) -> (u8, usize) {
    (u8::from(!holds(name, "humanoid")), name.len())
}

/// Whether `haystack` holds `needle`, in any case, without allocating.
fn holds(haystack: &str, needle: &str) -> bool {
    let needle = needle.as_bytes();
    haystack.len() >= needle.len()
        && haystack
            .as_bytes()
            .windows(needle.len())
            .any(|window| window.eq_ignore_ascii_case(needle))
}

#[cfg(test)]
mod tests {
    use super::*;
    use fmt_swtor::jba::{BoneKeys, Decoding};
    use fmt_swtor::math::V3;

    /// A 31-frame clip at 30 fps whose last frame is `last` for every bone.
    fn clip(bones: Vec<BoneKeys>) -> Jba {
        Jba {
            length: 1.0,
            fps: 30.0,
            frames: 31,
            bones,
            root_motion: Default::default(),
        }
    }

    fn bone(name: Option<&str>, last: Quat) -> BoneKeys {
        let mut rotations = vec![Quat::IDENTITY; 31];
        rotations[30] = last;
        BoneKeys {
            name: name.map(str::to_string),
            decoding: Decoding::default(),
            rotations,
            translations: vec![V3::new(0.0, 0.0, 0.0); 31],
            moves: false,
        }
    }

    #[test]
    fn a_value_is_a_search_or_a_literal() {
        assert!(searches("find:mv_walk"));
        assert!(searches("  find:mv_walk  "));
        assert!(!searches("/resources/art/anim/mv_walk.jba"));
        assert!(!searches("0123456789abcdef"));
        assert_eq!(queries("find:mv_walk"), ["mv_walk"]);
        assert_eq!(
            queries("find:mv_walk_fwd find:mv_run_fwd"),
            ["mv_walk_fwd", "mv_run_fwd"]
        );
        // A path with spaces stays one literal value.
        assert!(queries("/clips/idle one.jba").is_empty());
    }

    #[test]
    fn a_search_wants_a_jba_and_prefers_the_humanoid_ones() {
        let names = [
            "/resources/art/dynamic/creature/anim/idle.jba",
            "/resources/art/dynamic/humanoid/human/anim/female/hfs/cb_unarmed_idle.jba",
            "/resources/art/dynamic/humanoid/human/anim/male/hms/cb_unarmed_idle.jba",
            "/resources/art/dynamic/humanoid/human/anim/male/hms/cb_unarmed_idle.fbx",
        ];
        assert_eq!(
            choose(names.iter().copied(), "cb_unarmed_idle"),
            Some("/resources/art/dynamic/humanoid/human/anim/male/hms/cb_unarmed_idle.jba")
        );
        // Not a clip at all.
        assert_eq!(choose(names.iter().copied(), ".mat"), None);
        // Any case, and any part of the name.
        assert_eq!(
            choose(names.iter().copied(), "UNARMED"),
            Some("/resources/art/dynamic/humanoid/human/anim/male/hms/cb_unarmed_idle.jba")
        );
    }

    #[test]
    fn the_shortest_path_wins_when_neither_is_humanoid() {
        let names = [
            "/a/very/long/path/to/anim/mv_sneak.jba",
            "/a/mv_sneak.jba",
            "/b/mv_sneak.jba",
        ];
        assert_eq!(
            choose(names.iter().copied(), "mv_sneak"),
            Some("/a/mv_sneak.jba")
        );
    }

    #[test]
    fn the_order_the_install_is_walked_in_does_not_matter() {
        let names = ["/z/mv_walk.jba", "/a/mv_walk.jba"];
        let forward = choose(names.iter().copied(), "mv_walk");
        let backward = choose(names.iter().rev().copied(), "mv_walk");
        assert_eq!(forward, Some("/a/mv_walk.jba"));
        assert_eq!(backward, forward);
    }

    #[test]
    fn a_search_of_the_lowered_text_answers_as_the_line_scan_does() {
        let text = "/anim/humanoid/bfa/cb_unarmed_idle.jba\r\n/anim/creature/Mv_Walk.jba\n\
                    /anim/humanoid/bmn/mv_walk.mat\n/anim/humanoid/bmn/MV_WALK.jba\n\
                    /anim/humanoid/bfn/mv_walk.jba\n/x/mv_walk_long.jba";
        let lower = text.to_ascii_lowercase();
        for query in [
            "mv_walk",
            "MV_WALK",
            "cb_unarmed_idle",
            "idle.jba",
            ".mat",
            "nothing",
            " ",
        ] {
            assert_eq!(
                choose_in(text, &lower, query),
                choose(text.lines(), query),
                "{query}"
            );
        }
    }

    #[test]
    fn an_empty_search_finds_nothing() {
        assert_eq!(choose(["/a/idle.jba"].into_iter(), "  "), None);
    }

    #[test]
    fn keyed_counts_the_skeleton_bones_a_clip_drives() {
        let clip = clip(vec![
            bone(Some("Bip01"), Quat::IDENTITY),
            bone(Some("head"), Quat::IDENTITY),
            // A 64-bit clip names no bones: the skeleton's order supplies them.
            bone(None, Quat::IDENTITY),
        ]);
        assert_eq!(keyed(&clip, &["Bip01", "head", "hand"]), 3);
        assert_eq!(keyed(&clip, &["Bip01", "tail"]), 1);
        assert_eq!(keyed(&clip, &[]), 0);
    }

    #[test]
    fn a_clip_that_ends_where_it_began_loops() {
        let still = clip(vec![bone(None, Quat::IDENTITY)]);
        assert_eq!(loop_gap(&still), (0.0, 0.0));
        assert!(loops(0.0, 0.0));

        let turned = clip(vec![bone(None, Quat::from_axis_degrees(V3::Z, 90.0))]);
        let (turn, moved) = loop_gap(&turned);
        assert!((turn - 90.0).abs() < 0.1, "{turn}");
        assert_eq!(moved, 0.0);
        assert!(!loops(turn, moved));
    }

    #[test]
    fn a_clip_that_walks_away_does_not_loop_even_turning_none_of_its_bones() {
        let mut away = bone(None, Quat::IDENTITY);
        away.translations[30] = V3::new(50.0, 0.0, 0.0);
        let (turn, moved) = loop_gap(&clip(vec![away]));
        assert_eq!(turn, 0.0);
        assert!((moved - 50.0).abs() < 1e-3, "{moved}");
        assert!(!loops(turn, moved), "3 cm is the limit");
        assert!(loops(turn, LOOP_MOVE_UNITS));
    }

    #[test]
    fn the_check_says_what_a_clip_is() {
        let check = Check {
            clip: "/anim/mv_walk_fwd.jba".into(),
            skeleton: SKELETON.into(),
            length: 1.0,
            fps: 30.0,
            frames: 31,
            clip_bones: 102,
            names: NameSource::Stored,
            keyed_bones: 102,
            skeleton_bones: 137,
            loop_turn_degrees: 0.4,
            loop_move_units: 1.2,
            loops: true,
        };
        let lines = check.lines();
        assert!(
            lines[0].contains("1.00 s at 30 fps, 31 frames"),
            "{lines:?}"
        );
        assert!(
            lines[1].contains("102 of the humanoid skeleton's 137 are driven"),
            "{lines:?}"
        );
        assert!(lines[2].contains("loops"), "{lines:?}");
        assert!(!check.drives_nothing());

        let nothing = Check {
            keyed_bones: 0,
            ..check
        };
        assert!(nothing.drives_nothing());
        assert!(
            nothing
                .lines()
                .iter()
                .any(|line| line.contains("does not move")),
            "{:?}",
            nothing.lines()
        );
    }

    #[test]
    fn a_run_resolves_each_value_and_keeps_literals() {
        let answers = resolve(
            &[
                "find:cb_unarmed_idle ps_stand_reference",
                "find:mv_walk",
                "/a/fallback.jba",
            ],
            |query| match query {
                "cb_unarmed_idle" => None,
                "ps_stand_reference" => Some("/fonts/ps_stand_reference.jba".to_string()),
                "mv_walk" => Some("/anim/mv_walk.jba".to_string()),
                _ => None,
            },
        );
        assert_eq!(answers[0].as_deref(), Ok("/fonts/ps_stand_reference.jba"));
        assert_eq!(answers[1].as_deref(), Ok("/anim/mv_walk.jba"));
        assert_eq!(answers[2].as_deref(), Ok("/a/fallback.jba"));
    }

    #[test]
    fn a_search_naming_nothing_is_an_error_rather_than_a_path() {
        let answers = resolve(&["find:"], |_| None);
        let error = answers[0].as_ref().expect_err("it names nothing");
        assert!(error.contains("names nothing"), "{error}");
    }

    #[test]
    fn a_search_nothing_answers_says_what_to_do() {
        let answers = resolve(&["find:mv_walk_fwd mv_run_fwd"], |_| None);
        let error = answers[0].as_ref().expect_err("nothing answers it");
        assert!(error.contains("`mv_walk_fwd` or `mv_run_fwd`"), "{error}");
        assert!(error.contains("names <path>"), "{error}");
    }

    #[test]
    fn a_missing_dictionary_is_the_error_said() {
        let Err(error) = Names::open(Path::new("/nonexistent/dict.txt")) else {
            panic!("a missing dictionary opens")
        };
        assert!(error.starts_with("/nonexistent/dict.txt: "), "{error}");
    }

    #[test]
    fn a_named_dictionary_is_the_one_used() {
        assert_eq!(
            named(Some("  my-dict.txt ")),
            Some(PathBuf::from("my-dict.txt"))
        );
        assert_eq!(named(Some("   ")), None);
        assert_eq!(named(None), None);
        assert_eq!(
            dictionary(Some("my-dict.txt")),
            Some(PathBuf::from("my-dict.txt"))
        );
    }

    #[test]
    fn a_64bit_clip_is_read_from_the_32bit_folder() {
        let dir = std::env::temp_dir().join(format!("openhero-clips32-{}", std::process::id()));
        let at = dir.join("anim/Humanoid/bfnnew");
        std::fs::create_dir_all(&at).unwrap();
        std::fs::write(at.join("mv_walk_forward.jba"), b"\0old").unwrap();
        let spec = "/resources/anim/humanoid/bfnnew/mv_walk_forward.jba";
        assert_eq!(
            readable_clip(b"JAWB\x02".to_vec(), spec, Some(&dir)).unwrap(),
            b"\0old"
        );
        // A 32-bit clip in the install is used as it is.
        assert_eq!(
            readable_clip(b"\0new".to_vec(), spec, Some(&dir)).unwrap(),
            b"\0new"
        );
        // Without a folder, the error names the setting.
        let error = readable_clip(b"JAWB\x02".to_vec(), spec, None).unwrap_err();
        assert!(error.contains(CLIPS_32BIT_VAR), "{error}");
        // A clip the folder lacks is named.
        let missing = "/resources/anim/humanoid/bfnnew/no_such_clip.jba";
        assert!(readable_clip(b"JAWB".to_vec(), missing, Some(&dir)).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_library_name_is_matched_whole_then_by_ending_then_anywhere() {
        let names: Vec<String> = [
            "dl_death_idle",
            "astro_dl_idle",
            "dl_idle_long",
            "ex_idle_1",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        assert_eq!(
            library_matches(&names, "dl_idle"),
            vec!["astro_dl_idle", "dl_idle_long"]
        );
        let exact: Vec<String> = vec!["dl_idle".into(), "astro_dl_idle".into()];
        assert_eq!(library_matches(&exact, "dl_idle")[0], "dl_idle");
    }

    #[test]
    fn the_body_table_lists_the_folders_with_other_names() {
        let lines: Vec<&str> = BODY_FOLDERS
            .lines()
            .filter(|l| !l.starts_with('#'))
            .collect();
        assert!(lines.contains(&"battledroid droid/battle"), "{lines:?}");
        assert!(lines.contains(&"lizard creature/veractyl"));
    }

    #[test]
    #[ignore]
    fn reads_real_character_specs_from_install() {
        let root = Install::find().expect("no install");
        let install = Install::open(&root).expect("open install");
        let bma = character_spec(&install, "bma").expect("bma spec");
        assert_eq!(
            bma.anim_folder_path().as_deref(),
            Some("/resources/anim/humanoid/bmanew")
        );
        assert_eq!(bma.is_female(), Some(false));
        assert!(bma.is_humanoid());
        assert_eq!(
            body_folder(&install, "battledroid").as_deref(),
            Some("/resources/anim/droid/battle")
        );
        let acklay = character_spec(&install, "acklay").expect("acklay spec");
        assert_eq!(
            acklay.anim_metadata_paths(),
            vec![
                "/resources/anim/creature/am_creature.xml",
                "/resources/anim/creature/am_acklay.xml",
            ]
        );
    }
}
