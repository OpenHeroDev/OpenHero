//! The parts there are to build with.
//!
//! OpenHero's own are in `data/saber-parts`, and an addon can add more in a
//! `saber-parts/` folder. Either way a folder holds, for each part, the
//! `<name>.glb` and `<name>_mask.png` that `scripts/convert-saber-part.py`
//! writes. A `parts.txt` beside them says who made them:
//!
//! ```text
//! author Joshua Crum (Brisingr42)
//! license CC BY-SA 4.0
//! source https://ko-fi.com/brisingr42
//! name hex_shroud Hex Grip       # what the player reads (optional)
//! both-ends sentinel_shroud      # a shroud a blade can go on either end of
//! crossguard oath_emitter        # an emitter with a guard to its sides
//! blade bane_emitter 60          # where its blade starts, in mm (optional)
//! ```
//!
//! Without a `blade` line, an emitter's opening is measured on its model.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::blade::{COLOURS, Colour};
use crate::glb::{self, Header, MAX_FILE, Model, Picture};
use crate::{Kind, design::Hilt, finish::FINISHES};

/// The folder that holds parts, in an addon and in OpenHero's own `data`.
pub const FOLDER: &str = "saber-parts";

/// OpenHero's own parts: `data/saber-parts` under the working folder, else
/// beside the program, which is where a release keeps it.
// TODO(#174): move these parts into an addon of their own. Until then this is
// the only thing that is not already the same for them as for an addon's.
pub fn built_in() -> Option<PathBuf> {
    let here = Path::new("data").join(FOLDER);
    if here.is_dir() {
        return Some(here);
    }
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|dir| dir.join(&here)))
        .filter(|dir| dir.is_dir())
}

/// Every folder of parts there is: OpenHero's own, then those of `addons`,
/// the folders of the addons that are on, in load order.
pub fn folders<P: AsRef<Path>>(addons: impl IntoIterator<Item = P>) -> Vec<PathBuf> {
    let addons = addons.into_iter().map(|a| a.as_ref().join(FOLDER));
    built_in()
        .into_iter()
        .chain(addons.filter(|dir| dir.is_dir()))
        .collect()
}

/// The plain connector that is always there. It is drawn by OpenHero itself,
/// so any addon's emitters and shrouds make a double-bladed hilt.
pub const PLAIN_CONNECTOR: &str = "plain_connector";
/// Its radius: that of the parts' joints.
const PLAIN_RADIUS: f32 = 0.017_78;

/// Who made a part, from its folder's `parts.txt`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Credit {
    pub author: Option<String>,
    pub license: Option<String>,
    pub source: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Part {
    pub id: String,
    pub name: String,
    pub header: Header,
    /// Whether a shroud joins at both ends, so a double-bladed hilt needs
    /// only one and no connector.
    pub both_ends: bool,
    /// Whether an emitter has a crossguard. Its model has the guard along X,
    /// and it is drawn a quarter turn round, along Z.
    pub crossguard: bool,
    /// Where the blade starts on an emitter: a height in metres above its
    /// lower joint. Prongs and claws can reach past it. Other parts have no
    /// blade, and this is their length.
    pub blade: f32,
    pub credit: Credit,
    /// `None` for the plain sections.
    file: Option<PathBuf>,
}

/// A part's model and the mask of its two colour areas.
#[derive(Debug, Clone, PartialEq)]
pub struct Loaded {
    pub model: Model,
    pub mask: Picture,
}

#[derive(Debug, Clone)]
pub struct Catalog {
    parts: BTreeMap<String, Part>,
    /// The blade colours to pick from: [`COLOURS`], or the colours of all the
    /// install's color crystals once those are read.
    pub colours: Arc<[&'static Colour]>,
    /// What could not be read, for the log.
    pub problems: Vec<String>,
}

impl Default for Catalog {
    fn default() -> Catalog {
        Catalog {
            parts: BTreeMap::new(),
            colours: COLOURS.iter().collect(),
            problems: Vec::new(),
        }
    }
}

#[derive(Default)]
struct Notes {
    credit: Credit,
    names: BTreeMap<String, String>,
    both_ends: Vec<String>,
    crossguards: Vec<String>,
    /// In metres.
    blades: BTreeMap<String, f32>,
}

impl Notes {
    fn parse(text: &str) -> Result<Notes, String> {
        let mut out = Notes::default();
        for (at, line) in text.lines().enumerate() {
            let line = line.split(" #").next().unwrap_or_default().trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let (key, value) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
            let value = value.trim();
            let text = (!value.is_empty()).then(|| value.to_string());
            match key {
                "author" => out.credit.author = text,
                "license" => out.credit.license = text,
                "source" => out.credit.source = text,
                "both-ends" => out
                    .both_ends
                    .extend(value.split_whitespace().map(str::to_ascii_lowercase)),
                "crossguard" => out
                    .crossguards
                    .extend(value.split_whitespace().map(str::to_ascii_lowercase)),
                "name" if value.contains(' ') => {
                    let (id, name) = value.split_once(' ').unwrap_or_default();
                    out.names
                        .insert(id.to_ascii_lowercase(), name.trim().to_string());
                }
                "blade" => {
                    let (id, height) = value.split_once(char::is_whitespace).unwrap_or_default();
                    let height = height.trim().parse::<f32>().ok();
                    let Some(height) = height.filter(|mm| (0.0..=1000.0).contains(mm)) else {
                        return Err(format!(
                            "line {}: \"blade\" needs a part and a height in millimetres",
                            at + 1
                        ));
                    };
                    out.blades.insert(id.to_ascii_lowercase(), height / 1000.0);
                }
                _ => return Err(format!("line {}: cannot read \"{line}\"", at + 1)),
            }
        }
        Ok(out)
    }
}

/// `hex_shroud` as "Hex Shroud".
pub(crate) fn title(id: &str) -> String {
    id.split(['_', '-'])
        .filter(|w| !w.is_empty())
        .map(|w| w[..1].to_uppercase() + &w[1..])
        .collect::<Vec<_>>()
        .join(" ")
}

fn read_capped(path: &Path) -> Result<Vec<u8>, String> {
    let size = std::fs::metadata(path).map_err(|e| e.to_string())?.len();
    if size > MAX_FILE {
        return Err(format!("{size} bytes is too large"));
    }
    std::fs::read(path).map_err(|e| e.to_string())
}

/// A part's file up to the end of its JSON, which says what the part is.
fn read_start(path: &Path) -> Result<Vec<u8>, String> {
    use std::io::Read;
    let mut file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut out = vec![0; 20];
    file.read_exact(&mut out).map_err(|e| e.to_string())?;
    let json = u32::from_le_bytes([out[12], out[13], out[14], out[15]]);
    let json = u64::from(json).min(MAX_FILE);
    file.take(json)
        .read_to_end(&mut out)
        .map_err(|e| e.to_string())?;
    Ok(out)
}

fn plain(id: &str, kind: Kind, length: f32) -> Part {
    Part {
        id: id.to_string(),
        name: title(id),
        header: Header { kind, length },
        both_ends: true,
        crossguard: false,
        blade: length,
        credit: Credit::default(),
        file: None,
    }
}

impl Catalog {
    /// Reads the parts in `folders` (see [`folders`]) in
    /// order: a later part takes the place of an earlier one of its name.
    pub fn read<P: AsRef<Path>>(folders: impl IntoIterator<Item = P>) -> Catalog {
        let mut out = Catalog::default();
        let part = plain(PLAIN_CONNECTOR, Kind::Connector, 0.0406);
        out.parts.insert(part.id.clone(), part);
        for folder in folders {
            out.read_folder(folder.as_ref());
        }
        out
    }

    fn read_folder(&mut self, folder: &Path) {
        let Ok(entries) = std::fs::read_dir(folder) else {
            return;
        };
        let notes_path = folder.join("parts.txt");
        let notes = match std::fs::read_to_string(&notes_path).map(|t| Notes::parse(&t)) {
            Ok(Ok(notes)) => notes,
            Ok(Err(e)) => {
                self.problem(&notes_path, &e);
                Notes::default()
            }
            Err(_) => Notes::default(),
        };
        let mut files: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("glb")))
            .collect();
        files.sort();
        for file in files {
            let id = file
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or_default()
                .to_ascii_lowercase();
            let sound = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '-';
            if id.is_empty() || !id.chars().all(sound) {
                self.problem(&file, "a part's file name is letters, digits, - and _");
                continue;
            }
            match read_start(&file).and_then(|bytes| glb::header(&bytes)) {
                Ok(header) => {
                    // A model that cannot be read is reported when it is
                    // loaded.
                    let measured = || {
                        let bytes = read_capped(&file).ok()?;
                        glb::opening(&bytes).ok().flatten()
                    };
                    let blade = match header.kind {
                        Kind::Emitter => notes.blades.get(&id).copied().or_else(measured),
                        _ => None,
                    };
                    let part = Part {
                        blade: blade.map_or(header.length, |b| b.min(header.length)),
                        name: notes.names.get(&id).cloned().unwrap_or_else(|| title(&id)),
                        both_ends: notes.both_ends.contains(&id),
                        crossguard: notes.crossguards.contains(&id),
                        credit: notes.credit.clone(),
                        file: Some(file),
                        header,
                        id: id.clone(),
                    };
                    self.parts.insert(id, part);
                }
                Err(e) => self.problem(&file, &e),
            }
        }
    }

    fn problem(&mut self, path: &Path, what: &str) {
        self.problems.push(format!("{}: {what}", path.display()));
    }

    pub fn get(&self, id: &str) -> Option<&Part> {
        self.parts.get(id)
    }

    pub fn parts(&self) -> impl Iterator<Item = &Part> {
        self.parts.values()
    }

    pub fn of_kind(&self, kind: Kind) -> impl Iterator<Item = &Part> {
        self.parts().filter(move |p| p.header.kind == kind)
    }

    /// Whether there is any part besides the plain connector.
    pub fn has_parts(&self) -> bool {
        self.parts().any(|p| p.file.is_some())
    }

    /// [`crate::hilt::layout`] with these parts.
    pub fn layout(&self, hilt: &Hilt) -> Result<crate::hilt::Layout, String> {
        crate::hilt::layout(hilt, |id| {
            self.get(id).map(|p| crate::hilt::Measures {
                kind: p.header.kind,
                length: p.header.length,
                blade: p.blade,
            })
        })
    }

    pub fn load(&self, id: &str) -> Result<Loaded, String> {
        let part = self
            .get(id)
            .ok_or_else(|| format!("no part is called {id}"))?;
        let Some(file) = &part.file else {
            return Ok(Loaded {
                model: cylinder(part.header),
                mask: Picture::plain([255, 0, 255, 255]),
            });
        };
        let said = |path: &Path, e: String| format!("{}: {e}", path.display());
        let model = read_capped(file)
            .and_then(|b| glb::read(&b))
            .map_err(|e| said(file, e))?;
        // A part without a mask keeps its own colours.
        let mask = file.with_file_name(format!(
            "{}_mask.png",
            file.file_stem().unwrap_or_default().to_string_lossy()
        ));
        let mask = if mask.is_file() {
            read_capped(&mask)
                .and_then(|b| Picture::from_png(&b))
                .map_err(|e| said(&mask, e))?
        } else {
            Picture::plain([0, 0, 255, 255])
        };
        Ok(Loaded { model, mask })
    }

    /// A hilt picked by `seed` from what there is, or `None` when a kind of
    /// part it needs is missing. The same seed picks the same hilt.
    pub fn random(&self, seed: u64, double: bool) -> Option<Hilt> {
        // SplitMix64: small, and well spread for seeds that are close.
        let mut state = seed;
        let mut roll = |n: usize| {
            state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
            let mut z = state;
            z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
            ((z ^ (z >> 31)) % n as u64) as usize
        };
        let mut pick = |kind| {
            let of: Vec<&Part> = self.of_kind(kind).collect();
            (!of.is_empty()).then(|| of[roll(of.len())])
        };
        let (emitter, shroud) = (pick(Kind::Emitter)?, pick(Kind::Shroud)?);
        let hilt = if double {
            let connector = pick(Kind::Connector)?;
            let joined = (!shroud.both_ends).then_some(connector.id.as_str());
            Hilt::double(&emitter.id, &shroud.id, joined)
        } else {
            let pommel = pick(Kind::Pommel)?;
            Hilt::single(&emitter.id, &shroud.id, &pommel.id)
        };
        let main = roll(FINISHES.len());
        let accent = (main + 1 + roll(FINISHES.len() - 1)) % FINISHES.len();
        Some(hilt.finished(FINISHES[main].id, FINISHES[accent].id))
    }
}

/// A closed cylinder standing on the origin.
fn cylinder(header: Header) -> Model {
    const SIDES: u32 = 32;
    let (mut positions, mut normals, mut uvs) = (Vec::new(), Vec::new(), Vec::new());
    let mut indices = Vec::new();
    let ring = |i: u32| (std::f32::consts::TAU * i as f32 / SIDES as f32).sin_cos();
    for i in 0..=SIDES {
        let (x, z) = ring(i);
        for (y, v) in [(0.0, 1.0), (header.length, 0.0)] {
            positions.push([x * PLAIN_RADIUS, y, z * PLAIN_RADIUS]);
            normals.push([x, 0.0, z]);
            uvs.push([i as f32 / SIDES as f32, v]);
        }
        if i < SIDES {
            let a = i * 2;
            indices.extend([a, a + 2, a + 3, a, a + 3, a + 1]);
        }
    }
    for (y, up) in [(0.0, -1.0), (header.length, 1.0)] {
        let first = positions.len() as u32;
        for i in 0..SIDES {
            let (x, z) = ring(i);
            positions.push([x * PLAIN_RADIUS, y, z * PLAIN_RADIUS]);
            normals.push([0.0, up, 0.0]);
            uvs.push([x * 0.5 + 0.5, z * 0.5 + 0.5]);
            if i >= 2 {
                let (b, c) = if up > 0.0 { (i - 1, i) } else { (i, i - 1) };
                indices.extend([first, first + b, first + c]);
            }
        }
    }
    Model {
        header,
        positions,
        normals,
        uvs,
        indices,
        base: Picture::plain([150, 150, 150, 255]),
        rough_metal: Picture::plain([0, 107, 255, 255]),
        normal: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::glb::sample;

    /// A new folder of parts, removed when dropped.
    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Folder {
            let dir = std::env::temp_dir().join(format!("saber_{name}_{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Folder(dir)
        }

        fn put(&self, name: &str, bytes: impl AsRef<[u8]>) -> &Folder {
            std::fs::write(self.0.join(name), bytes).unwrap();
            self
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_folder_of_parts_is_read_with_its_credits() {
        let f = Folder::new("credits");
        f.put("hex_shroud.glb", sample("shroud", 0.127))
            .put("Bane_Emitter.glb", sample("emitter", 0.1))
            .put("broken.glb", "not a model")
            .put(
                "parts.txt",
                "author A Maker\nlicense CC BY-SA 4.0\nname hex_shroud Six Sides # note\nboth-ends hex_shroud\n",
            );
        let c = Catalog::read([&f.0]);
        let hex = c.get("hex_shroud").unwrap();
        assert_eq!(hex.name, "Six Sides");
        assert!(hex.both_ends);
        assert_eq!(hex.credit.author.as_deref(), Some("A Maker"));
        assert_eq!(c.get("bane_emitter").unwrap().name, "Bane Emitter");
        assert_eq!(c.problems.len(), 1, "{:?}", c.problems);
        assert!(c.problems[0].contains("broken.glb"));
        // Found by its lower-case name, loaded from the file as it is named.
        c.load("bane_emitter").unwrap();
    }

    #[test]
    fn a_blade_height_in_the_notes_wins_and_moves_only_the_blade() {
        let f = Folder::new("blade");
        f.put("a.glb", sample("emitter", 0.1))
            .put("b.glb", sample("emitter", 0.1))
            .put("c.glb", sample("emitter", 0.1))
            .put("s.glb", sample("shroud", 0.13))
            .put("p.glb", sample("pommel", 0.04))
            .put("parts.txt", "blade A 62.5\nblade c 400\nblade s 10\n");
        let c = Catalog::read([&f.0]);
        assert!(c.problems.is_empty(), "{:?}", c.problems);
        let blade = |id: &str| c.get(id).unwrap().blade;
        assert!((blade("a") - 0.0625).abs() < 1e-6);
        // This model has no rim to measure, so its blade starts at its top.
        assert_eq!(blade("b"), 0.1);
        // A blade starts no higher than its part.
        assert_eq!(blade("c"), 0.1);
        assert_eq!(blade("s"), 0.13);
        let of = |emitter: &str| c.layout(&Hilt::single(emitter, "s", "p")).unwrap();
        assert_eq!(of("a").length, of("b").length);
        assert!((of("b").blades[0].height - of("a").blades[0].height - 0.0375).abs() < 1e-6);
        for bad in [
            "blade",
            "blade a",
            "blade a high",
            "blade a -3",
            "blade a NaN",
        ] {
            assert!(Notes::parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn without_folders_only_the_plain_connector_is_there() {
        let c = Catalog::read(["/nowhere/at/all"]);
        assert!(!c.has_parts());
        assert!(c.random(1, false).is_none());
        let plain = c.load(PLAIN_CONNECTOR).unwrap().model;
        // Every triangle faces the way its normals say.
        for t in plain.indices.chunks_exact(3) {
            let [a, b, d] = [t[0], t[1], t[2]].map(|i| plain.positions[i as usize]);
            let (u, v) = (
                [b[0] - a[0], b[1] - a[1], b[2] - a[2]],
                [d[0] - a[0], d[1] - a[1], d[2] - a[2]],
            );
            let face = [
                u[1] * v[2] - u[2] * v[1],
                u[2] * v[0] - u[0] * v[2],
                u[0] * v[1] - u[1] * v[0],
            ];
            let n = plain.normals[t[0] as usize];
            assert!(face[0] * n[0] + face[1] * n[1] + face[2] * n[2] > 0.0);
        }
    }

    #[test]
    fn random_hilts_can_be_built_and_a_missing_part_is_named() {
        let f = Folder::new("random");
        f.put("a.glb", sample("emitter", 0.1))
            .put("b.glb", sample("shroud", 0.13))
            .put("c.glb", sample("shroud", 0.2))
            .put("d.glb", sample("pommel", 0.04))
            .put("parts.txt", "both-ends c");
        let c = Catalog::read([&f.0]);
        assert!(c.problems.is_empty(), "{:?}", c.problems);
        let mut lengths = std::collections::BTreeSet::new();
        for seed in 0..40 {
            for double in [false, true] {
                let hilt = c.random(seed, double).unwrap();
                assert_eq!(Some(&hilt), c.random(seed, double).as_ref());
                let layout = c.layout(&hilt).unwrap();
                assert_eq!(layout.blades.len(), if double { 2 } else { 1 });
                lengths.insert((layout.length * 1000.0) as u32);
            }
        }
        assert_eq!(lengths.len(), 4, "both shrouds, single and double");
        let gone = Hilt::single("a", "lost", "d");
        assert_eq!(c.layout(&gone).unwrap_err(), "no part is called lost");
    }
}
