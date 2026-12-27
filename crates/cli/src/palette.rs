//! `tor palette`: a recolourable material's palette, its mask and the hue it
//! gives its diffuse, printed headlessly so the model this project uses can be
//! checked against real art before anything is drawn.
//!
//! Two ways in: one material by name or path, or `--area` for every
//! recolourable material an area places, one line each, with the ones whose
//! numbers look wrong named at the end. Both print each part of the model
//! rather than a verdict — the numbers as offsets, the mask's red and green for
//! the amount and the palette, the palette map's colours across its width —
//! because each is a step of the game's own `SkinB` pixel shader. Nothing here
//! needs a window or a GPU.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use fmt_swtor::dds;
use fmt_swtor::mat::{self, SurfacePalette};
use swtor_world::areas;
use swtor_world::materials::{Files, recolour_candidates};
use swtor_world::palette::{self, Recolour};
use tor_vfs::Install;

use crate::coverage;

/// One material: `tor palette <mat name|path>`.
pub fn show(install: &Install, name: &str) {
    let Some(path) = mat::install_path(name) else {
        println!(
            "{name}: not a material name or path (an area's materials: tor palette --area <area id>)"
        );
        return;
    };
    match probe(install, &path) {
        Probe::Missing => println!("{path}: not in the install"),
        Probe::Broken(why) => println!("{path}: {why}"),
        Probe::Plain(shader) => {
            println!("{path}");
            println!("  shader: {shader}");
            println!("  not recolourable: it names no palette map, mask map or palette numbers");
        }
        Probe::Recoloured(one) => println!("{}", one.dump()),
    }
}

/// Every recolourable material an area places: `tor palette --area <id>`. Each
/// gets a line; `all` gives each the full dump. The ones whose numbers or mask
/// raise a doubt are repeated at the end, so a whole area can be judged at
/// once.
pub fn area(install: &Install, id: &str, all: bool) {
    let one = sweep(install, id, &mut Probes::default());
    if let Some(error) = &one.error {
        eprintln!("{error}");
        std::process::exit(1);
    }
    println!("{}", one.report(all));
}

/// Every area the install names, swept in one pass: `tor palette --areas`. Each
/// area gets a line, and the materials that raise a doubt are listed once at
/// the end with the areas they appear in, so recolouring can be checked across
/// the whole game rather than one area at a time. Areas are found by name, so
/// without a hash dictionary (`--names dict.txt`) there are none to sweep.
pub fn areas(install: &Install, all: bool) {
    let ids = area_ids(install);
    let unnamed = install.unnamed().count();
    if ids.is_empty() {
        println!("{}", nothing_named(unnamed));
        return;
    }
    println!(
        "{} areas named in the install{}",
        ids.len(),
        if unnamed > 0 {
            format!(
                "; {unnamed} entries are unnamed, so areas among them are not swept (--names dict.txt)"
            )
        } else {
            String::new()
        }
    );
    // One sweep's worth of probes: a material placed in many areas is read
    // and measured once, not once per area. The areas come first, then the
    // report is built from them, so it is a value a test can pin.
    let mut probes = Probes::default();
    let sweeps: Vec<Sweep> = ids
        .iter()
        .map(|id| sweep(install, id, &mut probes))
        .collect();
    println!("{}", sweep_report(&sweeps, ids.len(), unnamed, all));
}

/// What `tor palette --areas` says when a hash dictionary names no areas:
/// there is nothing to sweep, how to name them, and how many entries stay
/// unnamed without one.
fn nothing_named(unnamed: usize) -> String {
    let mut lines = vec![
        "no areas are named in the install, so none can be swept".to_string(),
        "a hash dictionary names them: tor palette --areas --names dict.txt".to_string(),
    ];
    if unnamed > 0 {
        lines.push(format!("{unnamed} entries stay unnamed without one"));
    }
    lines.join("\n")
}

/// The whole `tor palette --areas` report as text: a line per area (with every
/// material's dump after it under `all`), then the totals, the recolourable
/// materials that raise a doubt with the areas they appear in, the areas that
/// could not be read, and the verify line.
fn sweep_report(sweeps: &[Sweep], named: usize, unnamed: usize, all: bool) -> String {
    let mut lines = vec![format!(
        "{named} areas named in the install{}",
        if unnamed > 0 {
            format!(
                "; {unnamed} entries are unnamed, so areas among them are not swept (--names dict.txt)"
            )
        } else {
            String::new()
        }
    )];
    let mut swept = 0;
    let mut not_read: Vec<String> = Vec::new();
    let mut placed = 0;
    let mut recolourable: BTreeSet<String> = BTreeSet::new();
    let mut doubtful: BTreeMap<String, (BTreeSet<String>, BTreeSet<String>)> = BTreeMap::new();
    for one in sweeps {
        if let Some(error) = &one.error {
            not_read.push(format!("{}: {error}", one.id));
            continue;
        }
        swept += 1;
        placed += one.placed;
        for material in &one.recolourable {
            recolourable.insert(material.path.clone());
        }
        let found = one.doubtful();
        for (material, doubts) in &found {
            let entry = doubtful.entry(material.path.clone()).or_default();
            entry.0.insert(one.id.clone());
            entry.1.extend(doubts.iter().cloned());
        }
        lines.push(format!(
            "  {}  {} materials, {} recolourable, {} to look at",
            one.id,
            one.placed,
            one.recolourable.len(),
            found.len()
        ));
        if all {
            for material in &one.recolourable {
                lines.push(material.dump());
                lines.push(String::new());
            }
        }
    }
    lines.push(String::new());
    lines.push(format!(
        "{swept} areas swept, {} not read; {placed} materials placed, {} recolourable",
        not_read.len(),
        recolourable.len()
    ));
    if doubtful.is_empty() {
        lines.push(
            "no recolourable material raises a doubt: each mask covers some texels and reads red and green, and each palette either shifts or takes a palette map".to_string(),
        );
    } else {
        lines.push(String::new());
        lines.push(format!(
            "{} recolourable materials to look at, in {} areas:",
            doubtful.len(),
            doubtful
                .values()
                .flat_map(|(where_, _)| where_.iter())
                .collect::<BTreeSet<_>>()
                .len()
        ));
        for (path, (where_, doubts)) in &doubtful {
            lines.push(format!("  {path}"));
            lines.push(format!(
                "    {}; in {}",
                doubts.iter().cloned().collect::<Vec<_>>().join("; "),
                where_.iter().cloned().collect::<Vec<_>>().join(", ")
            ));
        }
    }
    if !not_read.is_empty() {
        lines.push(String::new());
        lines.push(format!("{} not read:", not_read.len()));
        for line in &not_read {
            lines.push(format!("  {line}"));
        }
    }
    lines.push(String::new());
    lines.push(
        "[verify] the palette's neutral numbers are read from KJK's field names; the mask's red and green, the palette choice, and the palette map's uv and level of detail are read from the game's own SkinB pixel shader in shaders.bin."
            .to_string(),
    );
    lines.join("\n")
}

/// What one sweep has probed, by material path: a material placed in many
/// areas is read, decoded and measured once for the whole sweep. The pixels
/// themselves are not kept (see [`One`]), so a game's worth of textures does
/// not have to fit in memory at once. The area's models are read through the
/// same sweep too, so a prop shared between areas is parsed once.
#[derive(Default)]
struct Probes {
    read: BTreeMap<String, Arc<Probe>>,
    models: coverage::Models,
}

impl Probes {
    fn probe(&mut self, files: &dyn Files, path: &str) -> Arc<Probe> {
        if let Some(probe) = self.read.get(path) {
            return Arc::clone(probe);
        }
        let made = Arc::new(probe(files, path));
        self.read.insert(path.to_string(), Arc::clone(&made));
        made
    }
}

/// One area's sweep, gathered before anything is printed.
struct Sweep {
    id: String,
    /// Materials the area places, and how many of those recolour nothing.
    placed: usize,
    plain: usize,
    /// Shared with the sweep's cache: the same material placed in another
    /// area is this same entry, not a second read.
    recolourable: Vec<Arc<One>>,
    /// Materials that could not be read, with why.
    not_read: Vec<String>,
    /// Why the area itself could not be read.
    error: Option<String>,
}

impl Sweep {
    /// The area's whole report as text: the header, a line or a full dump per
    /// recolourable material, the doubts listed again, the files that could
    /// not be read, and the verify line.
    fn report(&self, all: bool) -> String {
        let mut lines = vec![format!(
            "{}: {} materials placed, {} recolourable, {} not",
            self.id,
            self.placed,
            self.recolourable.len(),
            self.plain
        )];
        for material in &self.recolourable {
            if all {
                lines.push(material.dump());
                lines.push(String::new());
            } else {
                lines.push(material.line());
            }
        }
        let doubtful = self.doubtful();
        if doubtful.is_empty() {
            lines.push(format!(
                "none of the {} recolourable materials raise a doubt: each mask covers some texels and reads red and green, and each palette either shifts or takes a palette map",
                self.recolourable.len()
            ));
        } else {
            lines.push(String::new());
            lines.push(format!("{} to look at:", doubtful.len()));
            for (material, doubts) in &doubtful {
                lines.push(format!("  {}  {}", material.path, doubts.join("; ")));
            }
        }
        if !self.not_read.is_empty() {
            lines.push(String::new());
            lines.push(format!("{} not read:", self.not_read.len()));
            for line in &self.not_read {
                lines.push(format!("  {line}"));
            }
        }
        lines.push(String::new());
        lines.push(
            "[verify] the palette's neutral numbers are read from KJK's field names; the mask's red and green, the palette choice, and the palette map's uv and level of detail are read from the game's own SkinB pixel shader in shaders.bin."
                .to_string(),
        );
        lines.join("\n")
    }

    /// The recolourable materials that raise a doubt, with it.
    fn doubtful(&self) -> Vec<(&One, Vec<String>)> {
        self.recolourable
            .iter()
            .map(|one| (one.as_ref(), one.doubts()))
            .filter(|(_, doubts)| !doubts.is_empty())
            .collect()
    }
}

fn sweep(install: &Install, id: &str, probes: &mut Probes) -> Sweep {
    let mut out = Sweep {
        id: id.to_string(),
        placed: 0,
        plain: 0,
        recolourable: Vec::new(),
        not_read: Vec::new(),
        error: None,
    };
    let coverage = match coverage::collect(install, id, &mut probes.models) {
        Ok(coverage) => coverage,
        Err(e) => {
            out.error = Some(e);
            return out;
        }
    };
    out.placed = coverage.material_paths.len();
    for path in &coverage.material_paths {
        let probe = probes.probe(install, path);
        match &*probe {
            Probe::Recoloured(one) => out.recolourable.push(Arc::clone(one)),
            Probe::Plain(_) => out.plain += 1,
            Probe::Missing => out.not_read.push(format!("{path}: not in the install")),
            Probe::Broken(why) => out.not_read.push(format!("{path}: {why}")),
        }
    }
    out
}

/// Every area the install names, sorted: found by the names a hash dictionary
/// gives, since an install only holds a path's hash.
pub(crate) fn area_ids(install: &Install) -> Vec<String> {
    let mut ids: BTreeSet<String> = BTreeSet::new();
    for hash in install
        .iter()
        .map(|(hash, _)| *hash)
        .chain(install.overridden().into_iter().map(|(hash, _)| hash))
    {
        if let Some(id) = install.name(hash).and_then(areas::area_id) {
            ids.insert(id);
        }
    }
    ids.into_iter().collect()
}

/// What reading a material found.
enum Probe {
    Missing,
    Broken(String),
    /// Read, but with nothing to recolour; the shader it uses.
    Plain(String),
    Recoloured(Arc<One>),
}

/// A recolourable material, read: the numbers, the maps it names, the sizes of
/// the ones the install has decoded, and what they do to the diffuse. The
/// pixels are dropped once measured, because a sweep keeps one of these per
/// material and a whole game's textures would not fit in memory.
struct One {
    path: String,
    shader: String,
    skin: bool,
    palettes: [SurfacePalette; 2],
    diffuse_path: String,
    /// The candidate found for each map, if any, and every candidate looked
    /// for when there is none.
    palette_path: Option<String>,
    palette_candidates: Vec<String>,
    mask_path: Option<String>,
    mask_candidates: Vec<String>,
    diffuse_size: Option<(u32, u32)>,
    mask_size: Option<(u32, u32)>,
    palette_map_size: Option<(u32, u32)>,
    /// The palette map's colour at each fifth of its length: (along, rgb).
    palette_colours: Vec<(f32, [u8; 3])>,
    measured: Option<palette::Measured>,
}

impl One {
    /// The full dump: everything the model reads and what it does, as text so
    /// it can be pinned by a test as well as printed.
    fn dump(&self) -> String {
        let mut lines = vec![
            self.path.clone(),
            format!("  shader: {}", self.shader),
            format!(
                "  recolourable{}",
                if self.skin {
                    ", with the skin saturation rule"
                } else {
                    ""
                }
            ),
        ];
        for (i, palette) in self.palettes.iter().enumerate() {
            lines.push(format!(
                "  palette {}: hue {:+.4} turns, saturation {:+.4}, brightness {:+.4}, contrast {:+.4}",
                i + 1,
                palette.hue,
                palette.saturation,
                palette.brightness,
                palette.contrast
            ));
            lines.push(format!(
                "             specular {:?}, metallic specular {:?}",
                palette.specular, palette.metallic_specular
            ));
        }
        lines.push(format!("  diffuse: {}", self.diffuse_path));
        lines.push(self.map_line(
            "palette map",
            &self.palette_path,
            &self.palette_candidates,
            self.palette_map_size,
        ));
        lines.push(self.map_line(
            "mask map",
            &self.mask_path,
            &self.mask_candidates,
            self.mask_size,
        ));
        if let Some((width, height)) = self.palette_map_size {
            let colours: Vec<String> = self
                .palette_colours
                .iter()
                .map(|(along, [r, g, b])| {
                    format!(
                        "{along:.2}: rgb({r},{g},{b}) hue {:.0}°",
                        palette::hue_degrees([*r, *g, *b])
                    )
                })
                .collect();
            lines.push(format!(
                "  palette map {width}x{height}, across its width: {}",
                colours.join(", ")
            ));
        }
        let (Some((mask_width, mask_height)), Some(measured)) = (self.mask_size, &self.measured)
        else {
            lines.push(
                "  cannot measure the shift: the diffuse or the mask is not readable".to_string(),
            );
            lines.push(self.doubts_line());
            return lines.join("\n");
        };
        let texels = measured.texels.max(1) as f64;
        lines.push(match self.diffuse_size {
            Some((width, height)) => {
                format!("  diffuse {width}x{height}, mask {mask_width}x{mask_height}")
            }
            None => format!("  mask {mask_width}x{mask_height}"),
        });
        let [r, g, b, a] = measured.mask;
        lines.push(format!(
            "  mask channels, min/mean/max: r {}/{}/{}, g {}/{}/{}, b {}/{}/{}, a {}/{}/{}",
            r.min, r.mean, r.max, g.min, g.mean, g.max, b.min, b.mean, b.max, a.min, a.mean, a.max
        ));
        for (i, covered) in measured.covered.iter().enumerate() {
            lines.push(format!(
                "  palette {} covers {covered} texels ({:.1}%)",
                i + 1,
                *covered as f64 * 100.0 / texels
            ));
        }
        lines.push(format!(
            "  mean hue of the covered texels: {:.0}° -> {:.0}°",
            measured.before_degrees, measured.after_degrees
        ));
        for example in &measured.examples {
            let (x, y) = example.at;
            lines.push(format!(
                "    ({x},{y}) mask {:?} rgb {:?} -> {:?}",
                example.mask, example.before, example.after
            ));
        }
        lines.push(self.doubts_line());
        lines.push(
            "  [verify] the palette's neutral numbers are read from KJK's field names; the mask's red and green, the palette choice, and the palette map's uv and level of detail are read from the game's own SkinB pixel shader in shaders.bin."
                .to_string(),
        );
        lines.join("\n")
    }

    /// One line for the area sweep: what the mask covers and the hue it gives,
    /// with any doubt after it.
    fn line(&self) -> String {
        let mut line = format!("{}  {}", self.path, self.shader);
        match (self.mask_size, &self.measured) {
            (Some((width, height)), Some(measured)) => {
                let texels = measured.texels.max(1) as f64;
                line.push_str(&format!(
                    "  mask {width}x{height}  covers {:.0}%/{:.0}%  hue {:.0}° -> {:.0}°",
                    measured.covered[0] as f64 * 100.0 / texels,
                    measured.covered[1] as f64 * 100.0 / texels,
                    measured.before_degrees,
                    measured.after_degrees
                ));
            }
            _ => line.push_str("  not measured"),
        }
        let doubts = self.doubts();
        if !doubts.is_empty() {
            line.push_str(&format!("  [{}]", doubts.join("; ")));
        }
        line
    }

    /// Every reason to look at this material by hand, named.
    fn doubts(&self) -> Vec<String> {
        let mut doubts = Vec::new();
        if self.palette_path.is_none() {
            doubts.push("palette map not in the install".to_string());
        }
        if self.mask_path.is_none() {
            doubts.push("mask map not in the install".to_string());
        }
        match (self.mask_size, &self.measured) {
            (Some(_), Some(measured)) => {
                let found = palette::doubts(
                    measured,
                    &self.palettes,
                    // A material that names a palette map but whose file is
                    // missing has already been named above; it is not also
                    // shifting nothing by accident.
                    self.palette_path.is_some(),
                );
                doubts.extend(found.into_iter().map(|doubt| doubt.text().to_string()));
            }
            (None, _) if self.mask_path.is_some() => {
                doubts.push("mask not decodable, so nothing was measured".to_string());
            }
            _ => {}
        }
        doubts
    }

    fn doubts_line(&self) -> String {
        let doubts = self.doubts();
        if doubts.is_empty() {
            "  no doubt: the mask applies, reads red and green, and the palettes shift".to_string()
        } else {
            format!("  to look at: {}", doubts.join("; "))
        }
    }

    fn map_line(
        &self,
        what: &str,
        path: &Option<String>,
        candidates: &[String],
        decoded: Option<(u32, u32)>,
    ) -> String {
        match (path, decoded) {
            (Some(path), Some((width, height))) => {
                format!("  {what}: {path} ({width}x{height})")
            }
            (Some(path), None) => format!("  {what}: {path} (not decodable)"),
            (None, _) => format!(
                "  {what}: not in the install (looked for {})",
                candidates.join(", ")
            ),
        }
    }
}

fn probe(files: &dyn Files, path: &str) -> Probe {
    let bytes = match files.read(path) {
        None => return Probe::Missing,
        Some(Err(e)) => return Probe::Broken(format!("unreadable: {e}")),
        Some(Ok(bytes)) => bytes,
    };
    let Ok(text) = std::str::from_utf8(&bytes) else {
        return Probe::Broken("not a text material".into());
    };
    let material = match mat::Material::read(text) {
        Ok(material) => material,
        Err(e) => return Probe::Broken(e.to_string()),
    };
    let shader = if material.derived.is_empty() {
        "(none named)".to_string()
    } else {
        material.derived.clone()
    };
    let Some(settings) = material.surface_maps().recolour else {
        return Probe::Plain(shader);
    };
    let Some(diffuse_name) = material.diffuse() else {
        return Probe::Broken("no diffuse map, so there is nothing to shift".into());
    };
    let diffuse_path = mat::full_path(diffuse_name);
    let (palette_path, palette_candidates) = found(files, &diffuse_path, &settings.palette_map);
    let (mask_path, mask_candidates) = found(files, &diffuse_path, &settings.mask_map);
    let mask = mask_path.as_deref().and_then(|path| decode(files, path));
    let palette_map = palette_path.as_deref().and_then(|path| decode(files, path));
    let diffuse = decode(files, &diffuse_path);
    let measured = match (&diffuse, &mask) {
        (Some(diffuse), Some(mask)) => Some(palette::measure(
            diffuse,
            &Recolour {
                palettes: settings.palettes,
                palette_map: palette_map.as_ref(),
                mask,
            },
            5,
        )),
        _ => None,
    };
    let palette_colours = palette_map
        .as_ref()
        .map(|map| {
            (0..=4)
                .map(|step| {
                    let along = step as f32 / 4.0;
                    let [r, g, b, _] = palette::along_palette_map(map, along);
                    (along, [r, g, b])
                })
                .collect()
        })
        .unwrap_or_default();
    // The pixels were only needed to measure the shift; what the report prints
    // is their sizes and the palette map's colours, so they are dropped here
    // and a sweep can keep one of these per material.
    Probe::Recoloured(Arc::new(One {
        path: path.to_string(),
        shader,
        skin: settings.skin,
        palettes: settings.palettes,
        diffuse_path,
        palette_path,
        palette_candidates,
        mask_path,
        mask_candidates,
        diffuse_size: diffuse.as_ref().map(|map| (map.width, map.height)),
        mask_size: mask.as_ref().map(|map| (map.width, map.height)),
        palette_map_size: palette_map.as_ref().map(|map| (map.width, map.height)),
        palette_colours,
        measured,
    }))
}

/// The first candidate of `name` that is in the install, with every candidate
/// looked for so a missing one can be named.
fn found(files: &dyn Files, diffuse: &str, name: &str) -> (Option<String>, Vec<String>) {
    let candidates = recolour_candidates(diffuse, name);
    for candidate in &candidates {
        if files.exists(candidate) {
            return (Some(candidate.clone()), candidates);
        }
    }
    (None, candidates)
}

fn decode(files: &dyn Files, path: &str) -> Option<dds::Decoded> {
    let bytes = files.read(path)?;
    let bytes = bytes.ok()?;
    dds::read(&bytes).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    /// An install held in memory, counting the reads of each path.
    #[derive(Default)]
    struct Map {
        files: BTreeMap<String, Vec<u8>>,
        reads: RefCell<BTreeMap<String, usize>>,
    }

    impl Map {
        fn file(mut self, path: &str, bytes: impl Into<Vec<u8>>) -> Self {
            self.files.insert(path.to_string(), bytes.into());
            self
        }

        fn reads(&self, path: &str) -> usize {
            self.reads.borrow().get(path).copied().unwrap_or(0)
        }
    }

    impl Files for Map {
        fn read(&self, path: &str) -> Option<Result<Vec<u8>, String>> {
            *self.reads.borrow_mut().entry(path.to_string()).or_default() += 1;
            self.files.get(path).cloned().map(Ok)
        }
    }

    /// An uncompressed BGRA texture, as the library's own tests build them.
    fn dds(width: u32, height: u32, colour: [u8; 4]) -> Vec<u8> {
        let mut out = vec![0u8; 128];
        out[0..4].copy_from_slice(b"DDS ");
        out[4..8].copy_from_slice(&124u32.to_le_bytes());
        out[12..16].copy_from_slice(&height.to_le_bytes());
        out[16..20].copy_from_slice(&width.to_le_bytes());
        out[76..80].copy_from_slice(&32u32.to_le_bytes());
        out[88..92].copy_from_slice(&32u32.to_le_bytes());
        for (i, mask) in [0x00ff_0000u32, 0x0000_ff00, 0x0000_00ff, 0xff00_0000]
            .iter()
            .enumerate()
        {
            out[92 + i * 4..96 + i * 4].copy_from_slice(&mask.to_le_bytes());
        }
        let bgra = [colour[2], colour[1], colour[0], colour[3]];
        for _ in 0..width * height {
            out.extend_from_slice(&bgra);
        }
        out
    }

    const RECOLOURABLE: &str = r"<Material><Derived>Garment</Derived>
  <input><semantic>DiffuseMap</semantic><type>texture</type><value>\art\x_d</value></input>
  <input><semantic>PaletteMap</semantic><type>texture</type><value>\art\x_h</value></input>
  <input><semantic>PaletteMaskMap</semantic><type>texture</type><value>\art\x_m</value></input>
  <input><semantic>palette1</semantic><type>vector4</type><value>0, 0.5, 0, 1</value></input>
  <input><semantic>palette2</semantic><type>vector4</type><value>0.5, 0.5, 0, 1</value></input>
</Material>";

    fn installed() -> Map {
        Map::default()
            .file("resources/art/x.mat", RECOLOURABLE)
            .file("resources/art/x_d.dds", dds(2, 2, [255, 0, 0, 255]))
            .file("resources/art/x_h.dds", dds(2, 1, [255, 0, 0, 255]))
            // The mask's green picks the second palette, whose hue is half a
            // turn: the red texture comes out cyan.
            .file("resources/art/x_m.dds", dds(1, 1, [0, 255, 0, 255]))
    }

    #[test]
    fn a_material_is_probed_once_and_reported_the_same_every_time() {
        let files = installed();
        let mut probes = Probes::default();
        let first = probes.probe(&files, "resources/art/x.mat");
        let again = probes.probe(&files, "resources/art/x.mat");
        assert!(Arc::ptr_eq(&first, &again), "one probe, shared");
        assert_eq!(files.reads("resources/art/x.mat"), 1);
        assert_eq!(files.reads("resources/art/x_d.dds"), 1);
        // A palette or mask map is looked for, then decoded: two reads of the
        // same path within one probe, but the probe itself happens once.
        assert_eq!(files.reads("resources/art/x_h.dds"), 2);

        let Probe::Recoloured(one) = &*first else {
            panic!("a recolourable material");
        };
        assert_eq!(one.palette_map_size, Some((2, 1)));
        assert_eq!(one.mask_size, Some((1, 1)));
        assert_eq!(one.diffuse_size, Some((2, 2)));
        assert!(one.measured.is_some(), "{:?}", one.doubts());
        // The pixels are dropped once measured; the palette map's colours are
        // what the dump prints, so they are kept.
        assert_eq!(one.palette_colours.len(), 5);

        // A second area asking for the same material prints exactly the same.
        let Probe::Recoloured(twice) = &*again else {
            unreachable!("the cached probe of a recolourable material");
        };
        assert_eq!(one.line(), twice.line());
        assert_eq!(one.doubts(), twice.doubts());
    }

    /// The whole dump of `RECOLOURABLE` with its three textures installed,
    /// exactly as `tor palette` prints it. A change to the wording, the order
    /// or a number has to be made here too, deliberately: a sweep reuses one
    /// probe per material, and this is what keeps that from changing what a
    /// reader sees.
    const DUMP: &str = "\
resources/art/x.mat
  shader: Garment
  recolourable
  palette 1: hue +0.0000 turns, saturation +0.5000, brightness +0.0000, contrast +1.0000
             specular [1.0, 1.0, 1.0], metallic specular [1.0, 1.0, 1.0]
  palette 2: hue +0.5000 turns, saturation +0.5000, brightness +0.0000, contrast +1.0000
             specular [1.0, 1.0, 1.0], metallic specular [1.0, 1.0, 1.0]
  diffuse: resources/art/x_d.dds
  palette map: resources/art/x_h.dds (2x1)
  mask map: resources/art/x_m.dds (1x1)
  palette map 2x1, across its width: 0.00: rgb(255,0,0) hue 0°, 0.25: rgb(255,0,0) hue 0°, 0.50: rgb(255,0,0) hue 0°, 0.75: rgb(255,0,0) hue 0°, 1.00: rgb(255,0,0) hue 0°
  diffuse 2x2, mask 1x1
  mask channels, min/mean/max: r 0/0/0, g 255/255/255, b 0/0/0, a 255/255/255
  palette 1 covers 0 texels (0.0%)
  palette 2 covers 4 texels (100.0%)
  mean hue of the covered texels: 0° -> 0°
    (0,0) mask [0, 255, 0, 255] rgb [255, 0, 0] -> [180, 180, 180]
    (1,0) mask [0, 255, 0, 255] rgb [255, 0, 0] -> [180, 180, 180]
    (0,1) mask [0, 255, 0, 255] rgb [255, 0, 0] -> [180, 180, 180]
    (1,1) mask [0, 255, 0, 255] rgb [255, 0, 0] -> [180, 180, 180]
  to look at: mask covers every texel
  [verify] the palette's neutral numbers are read from KJK's field names; the mask's red and green, the palette choice, and the palette map's uv and level of detail are read from the game's own SkinB pixel shader in shaders.bin.";

    #[test]
    fn the_dump_of_a_recolourable_material_is_pinned() {
        let files = installed();
        let Probe::Recoloured(one) = probe(&files, "resources/art/x.mat") else {
            panic!("a recolourable material");
        };
        assert_eq!(one.dump(), DUMP);
    }

    #[test]
    fn the_dump_names_a_missing_mask_and_stops_before_the_verify_line() {
        // The same material without its mask texture.
        let files = Map::default()
            .file("resources/art/x.mat", RECOLOURABLE)
            .file("resources/art/x_d.dds", dds(2, 2, [255, 0, 0, 255]))
            .file("resources/art/x_h.dds", dds(2, 1, [255, 0, 0, 255]));
        let Probe::Recoloured(one) = probe(&files, "resources/art/x.mat") else {
            panic!("a recolourable material");
        };
        let text = one.dump();
        assert!(
            text.contains(
                "  mask map: not in the install (looked for resources/art/x_m.dds, resources/x_m.dds)"
            ),
            "{text}"
        );
        assert!(
            text.contains("  cannot measure the shift: the diffuse or the mask is not readable"),
            "{text}"
        );
        assert!(
            text.contains("  to look at: mask map not in the install"),
            "{text}"
        );
        assert!(!text.contains("[verify]"), "{text}");
    }

    /// One area that places `RECOLOURABLE`, with a material it could not read.
    fn one_area() -> Sweep {
        let files = installed();
        let Probe::Recoloured(one) = probe(&files, "resources/art/x.mat") else {
            panic!("a recolourable material");
        };
        Sweep {
            id: "4611686051284476033".to_string(),
            placed: 1,
            plain: 2,
            recolourable: vec![one],
            not_read: vec!["resources/art/gone.mat: not in the install".to_string()],
            error: None,
        }
    }

    /// `tor palette --area` for `one_area`: the header, the material's line,
    /// the doubt listed again, the file that could not be read, and the
    /// verify line.
    const AREA_REPORT: &str = "\
4611686051284476033: 1 materials placed, 1 recolourable, 2 not
resources/art/x.mat  Garment  mask 1x1  covers 0%/100%  hue 0° -> 0°  [mask covers every texel]

1 to look at:
  resources/art/x.mat  mask covers every texel

1 not read:
  resources/art/gone.mat: not in the install

[verify] the palette's neutral numbers are read from KJK's field names; the mask's red and green, the palette choice, and the palette map's uv and level of detail are read from the game's own SkinB pixel shader in shaders.bin.";

    /// `tor palette --areas` for one readable area (with the same material)
    /// and one area that could not be read.
    const SWEEP_REPORT: &str = "\
2 areas named in the install; 3 entries are unnamed, so areas among them are not swept (--names dict.txt)
  4611686051284476033  1 materials, 1 recolourable, 1 to look at

1 areas swept, 1 not read; 1 materials placed, 1 recolourable

1 recolourable materials to look at, in 1 areas:
  resources/art/x.mat
    mask covers every texel; in 4611686051284476033

1 not read:
  4611686051284476034: no area.dat

[verify] the palette's neutral numbers are read from KJK's field names; the mask's red and green, the palette choice, and the palette map's uv and level of detail are read from the game's own SkinB pixel shader in shaders.bin.";

    #[test]
    fn the_area_report_is_pinned() {
        assert_eq!(one_area().report(false), AREA_REPORT);
    }

    #[test]
    fn the_area_report_with_dumps_puts_each_dump_before_the_doubts() {
        // The dump already ends with its verify line; an area printed with
        // `--all` leaves a blank line after it, then the doubts' own blank.
        let expected = format!(
            "4611686051284476033: 1 materials placed, 1 recolourable, 2 not\n{DUMP}\n\n\n1 to look at:\n  resources/art/x.mat  mask covers every texel\n\n1 not read:\n  resources/art/gone.mat: not in the install\n\n[verify] the palette's neutral numbers are read from KJK's field names; the mask's red and green, the palette choice, and the palette map's uv and level of detail are read from the game's own SkinB pixel shader in shaders.bin."
        );
        assert_eq!(one_area().report(true), expected);
    }

    /// `tor palette --areas` with no area names in the install.
    const NOTHING_NAMED: &str = "\
no areas are named in the install, so none can be swept
a hash dictionary names them: tor palette --areas --names dict.txt
3 entries stay unnamed without one";

    #[test]
    fn the_no_areas_message_is_pinned() {
        assert_eq!(nothing_named(3), NOTHING_NAMED);
        // With nothing unnamed there is no third line to print.
        assert_eq!(
            nothing_named(0),
            concat!(
                "no areas are named in the install, so none can be swept\n",
                "a hash dictionary names them: tor palette --areas --names dict.txt"
            )
        );
    }

    #[test]
    fn the_sweep_report_is_pinned() {
        let mut broken = one_area();
        broken.id = "4611686051284476034".to_string();
        broken.error = Some("no area.dat".to_string());
        assert_eq!(
            sweep_report(&[one_area(), broken], 2, 3, false),
            SWEEP_REPORT
        );
    }
}
