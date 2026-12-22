//! What an area's files carry that could light it, read from the install
//! without a window: the per-room settings text `area.dat` holds (section
//! 3, whose layout is not worked out), every property its rooms use beyond
//! position, scale, rotation and parent, the texture coordinates its models
//! carry (a baked lightmap rides on a second set), and the inputs its
//! materials name that the reader does not use yet. `tor lights <area id>`
//! prints one area's; `tor lights --areas` sweeps every area the install
//! names and lists what each of those three turns up, once, with the areas
//! it appears in. A sweep reads each model's material names and each `.mat`
//! once, however many areas place them.
//!
//! Nothing here guesses a light: the point is to see whether the install
//! says where a room's light comes from — an ambient colour and a sun in
//! the settings text, a light placed as an instance, a lightmap beside a
//! model's diffuse — before the viewer picks one, so a run's lighting can
//! be checked against the files it came from.

use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use fmt_swtor::area::{self, Area, Prop};
use fmt_swtor::gr2;
use fmt_swtor::mat::{self, Material};

use crate::materials::Files;

/// The property ids the engine reads, in the order a report lists them.
/// Every other id a room uses is listed too: a light placed in a room would
/// be one of them.
const KNOWN: [(u32, &str); 4] = [
    (area::POSITION, "position"),
    (area::SCALE, "scale"),
    (area::ROTATION, "rotation"),
    (area::PARENT, "parent"),
];

/// One property id an area's rooms use, with how it is stored and where it
/// appears. An id the engine does not read keeps an example value, so a
/// light, a door flag or a trigger can be recognised by what it holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Property {
    pub id: u32,
    /// The name of one of the four the engine reads, or `None`.
    pub known: Option<&'static str>,
    /// How its first value is stored.
    pub kind: &'static str,
    pub instances: usize,
    pub rooms: usize,
    /// The first value seen, as text.
    pub example: String,
}

/// Whether an area's models carry a second texture coordinate set — the
/// channel a baked lightmap would ride on — and how many do.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct UvSets {
    pub models: usize,
    /// Models whose second set differs from the first on some vertex.
    pub with_second: usize,
}

/// One area's holdings, ready to print.
#[derive(Debug, Clone, PartialEq)]
pub struct Inventory {
    pub area: Area,
    /// Instances read, across every room.
    pub instances: usize,
    /// Every property id used, known and unknown.
    pub properties: Vec<Property>,
    pub uvs: UvSets,
    /// Material inputs the reader does not use, by name, with how many
    /// materials name each.
    pub unread: BTreeMap<String, usize>,
    /// The strings pulled out of the settings section.
    pub settings: Vec<String>,
    /// Assets that are not models, in the area's order.
    pub other_assets: Vec<String>,
    /// Files that could not be read or parsed, named.
    pub problems: Vec<String>,
}

/// `value` as a report writes it.
fn value_text(value: &Prop) -> String {
    match value {
        Prop::Bool(flag) => flag.to_string(),
        Prop::Int(number) => number.to_string(),
        Prop::Group(count) => format!("a group of {count}"),
        Prop::Word(bytes) => format!("{bytes:02x?}"),
        Prop::Long(number) => number.to_string(),
        Prop::Vec3(v) => format!("({:.3}, {:.3}, {:.3})", v[0], v[1], v[2]),
        Prop::Vec4(v) => format!("({:.3}, {:.3}, {:.3}, {:.3})", v[0], v[1], v[2], v[3]),
        Prop::Str(text) => {
            let cut: String = text.chars().take(40).collect();
            format!("\"{cut}\"")
        }
        Prop::Blob(bytes) => format!("a blob of {} bytes", bytes.len()),
    }
}

/// Every property id `rooms` use, known ones first in `KNOWN`'s order and
/// the rest by how many instances use them.
pub fn properties(rooms: &[&[area::Instance]]) -> Vec<Property> {
    #[derive(Default)]
    struct Acc {
        kind: &'static str,
        instances: usize,
        rooms: usize,
        example: String,
    }
    let mut found: BTreeMap<u32, Acc> = BTreeMap::new();
    for instances in rooms {
        let mut here: BTreeSet<u32> = BTreeSet::new();
        for instance in *instances {
            for (id, value) in &instance.props {
                here.insert(*id);
                let acc = found.entry(*id).or_default();
                acc.instances += 1;
                if acc.kind.is_empty() {
                    acc.kind = value.kind();
                }
                if acc.example.is_empty() {
                    acc.example = value_text(value);
                }
            }
        }
        for id in here {
            found.entry(id).or_default().rooms += 1;
        }
    }
    let order = |property: &Property| match property.known {
        Some(name) => KNOWN
            .iter()
            .position(|(_, known)| *known == name)
            .unwrap_or(0),
        None => KNOWN.len(),
    };
    let mut out: Vec<Property> = found
        .into_iter()
        .map(|(id, acc)| Property {
            id,
            known: KNOWN
                .iter()
                .find(|(known, _)| *known == id)
                .map(|(_, name)| *name),
            kind: acc.kind,
            instances: acc.instances,
            rooms: acc.rooms,
            example: acc.example,
        })
        .collect();
    out.sort_by(|a, b| {
        order(a)
            .cmp(&order(b))
            .then(b.instances.cmp(&a.instances))
            .then(a.id.cmp(&b.id))
    });
    out
}

/// What `models` carry in their vertices' second texture coordinate set.
pub fn uv_sets(models: &[&gr2::Model]) -> UvSets {
    let mut out = UvSets {
        models: models.len(),
        ..Default::default()
    };
    for model in models {
        let second = model.meshes.iter().any(|mesh| {
            mesh.vertices
                .iter()
                .any(|vertex| vertex.uv[1] != vertex.uv[0])
        });
        out.with_second += usize::from(second);
    }
    out
}

/// [`uv_sets`] for compact [`gr2::StaticModel`]s loaded via [`gr2::read_static`].
pub fn uv_sets_static(models: &[&gr2::StaticModel]) -> UvSets {
    let mut out = UvSets {
        models: models.len(),
        ..Default::default()
    };
    for model in models {
        let second = model.meshes.iter().any(|mesh| {
            mesh.vertices
                .iter()
                .enumerate()
                .any(|(i, vertex)| mesh.uv1.get(i).copied().unwrap_or([0.0, 0.0]) != vertex.uv)
        });
        out.with_second += usize::from(second);
    }
    out
}

/// The inputs `materials` name that the reader does not use, with how many
/// materials name each.
pub fn unread_inputs(materials: &[&Material]) -> BTreeMap<String, usize> {
    let mut out: BTreeMap<String, usize> = BTreeMap::new();
    for material in materials {
        let mut named: BTreeSet<&str> = BTreeSet::new();
        for input in &material.inputs {
            if !mat::reads_input(&input.semantic) && named.insert(&input.semantic) {
                *out.entry(input.semantic.clone()).or_default() += 1;
            }
        }
    }
    out
}

/// One area's files as both reports read them: the area, its rooms'
/// instances, its settings text and the models its rooms place.
struct Walk {
    area: Area,
    settings: Vec<String>,
    other_assets: Vec<String>,
    rooms: Vec<Vec<area::Instance>>,
    instances: usize,
    /// The `.gr2` assets its rooms place, once each, by asset id.
    models: BTreeMap<u64, String>,
    problems: BTreeSet<String>,
}

/// The install path of a model an area places.
fn model_path(path: &str) -> String {
    format!("/resources{}", path.replace('\\', "/"))
}

/// Read an area's own files: each room once, and the models they place.
fn walk(files: &dyn Files, area_id: &str) -> Result<Walk, String> {
    let base = crate::areas::area_folder(area_id);
    let bytes = match files.read(&format!("{base}/area.dat")) {
        None => return Err(format!("{base}/area.dat is not in the install")),
        Some(Err(error)) => return Err(format!("{base}/area.dat: {error}")),
        Some(Ok(bytes)) => bytes,
    };
    let area = area::read_area(&bytes).map_err(|error| format!("area.dat: {error}"))?;
    let settings = area::section(&bytes, 3)
        .map(area::texts)
        .unwrap_or_default();
    let other_assets: Vec<String> = area
        .assets
        .iter()
        .map(|(_, path)| path)
        .filter(|path| !path.ends_with(".gr2"))
        .cloned()
        .collect();

    let mut problems: BTreeSet<String> = BTreeSet::new();
    let mut rooms: Vec<Vec<area::Instance>> = Vec::new();
    let mut instances = 0;
    let mut models: BTreeMap<u64, String> = BTreeMap::new();
    for room in &area.rooms {
        let Some(Ok(room_bytes)) = files.read(&format!("{base}/{room}.dat")) else {
            problems.insert(format!("{room}: not in the install"));
            continue;
        };
        let read = match area::read_room(&room_bytes) {
            Ok(read) => read,
            Err(error) => {
                problems.insert(format!("{room}: {error}"));
                continue;
            }
        };
        instances += read.len();
        for instance in &read {
            let Some(path) = area.asset(instance.asset) else {
                continue;
            };
            if path.ends_with(".gr2") {
                models.insert(instance.asset, path.to_string());
            }
        }
        rooms.push(read);
    }
    Ok(Walk {
        area,
        settings,
        other_assets,
        rooms,
        instances,
        models,
        problems,
    })
}

/// Every model the area places, read as a compact [`gr2::StaticModel`]: the
/// single-area report needs each one's materials and texture coordinates.
fn models(
    files: &dyn Files,
    walk: &Walk,
    problems: &mut BTreeSet<String>,
) -> Vec<gr2::StaticModel> {
    let mut out = Vec::new();
    for path in walk.models.values() {
        match files.read(&model_path(path)) {
            Some(Ok(bytes)) => match gr2::read_static(&bytes) {
                Ok(model) => out.push(model),
                Err(error) => {
                    problems.insert(format!("{path}: {error}"));
                }
            },
            Some(Err(error)) => {
                problems.insert(format!("{path}: {error}"));
            }
            None => {
                problems.insert(format!("not in the install: {path}"));
            }
        }
    }
    out
}

/// Read an area and everything in it the single-area report needs.
pub fn inventory(files: &dyn Files, area_id: &str) -> Result<Inventory, String> {
    let walk = walk(files, area_id)?;
    let mut problems = walk.problems.clone();
    let unique = models(files, &walk, &mut problems);

    // Each material once, by the name its models give it.
    let mut cache = Cache::default();
    let names: BTreeSet<String> = unique
        .iter()
        .flat_map(|model| model.materials.iter().cloned())
        .collect();
    let materials = materials_by_name(files, &mut cache, &names, &mut problems);

    let placed: Vec<&gr2::StaticModel> = unique.iter().collect();
    let borrowed: Vec<&Material> = materials.iter().map(|material| material.as_ref()).collect();
    Ok(Inventory {
        uvs: uv_sets_static(&placed),
        unread: unread_inputs(&borrowed),
        properties: properties(&walk.rooms.iter().map(Vec::as_slice).collect::<Vec<_>>()),
        area: walk.area,
        instances: walk.instances,
        settings: walk.settings,
        other_assets: walk.other_assets,
        problems: problems.into_iter().collect(),
    })
}

/// `inventory` as lines for a terminal.
pub fn report(inventory: &Inventory) -> Vec<String> {
    let mut out = Vec::new();
    let area = &inventory.area;
    out.push(format!(
        "{} ({}): {} rooms, {} placed instances, {} assets",
        area.name,
        area.id,
        area.rooms.len(),
        inventory.instances,
        area.assets.len()
    ));

    out.push(format!(
        "  settings, section 3 (layout not known): {} strings",
        inventory.settings.len()
    ));
    for text in &inventory.settings {
        out.push(format!("    {text}"));
    }

    let known = inventory
        .properties
        .iter()
        .filter(|p| p.known.is_some())
        .count();
    out.push(format!(
        "  properties: {} ids, {} of them read",
        inventory.properties.len(),
        known
    ));
    for property in &inventory.properties {
        match property.known {
            Some(name) => out.push(format!(
                "    {name}: {} instances in {} rooms ({})",
                property.instances, property.rooms, property.kind
            )),
            None => out.push(format!(
                "    id 0x{:08x} ({}): {} instances in {} rooms; e.g. {}",
                property.id, property.kind, property.instances, property.rooms, property.example
            )),
        }
    }

    out.push(format!(
        "  texture coordinates: {} models, {} carrying a second set",
        inventory.uvs.models, inventory.uvs.with_second
    ));

    if inventory.unread.is_empty() {
        out.push("  material inputs: every input a material names is read".to_string());
    } else {
        let names: Vec<String> = inventory
            .unread
            .iter()
            .map(|(name, count)| format!("{name} in {count}"))
            .collect();
        out.push(format!(
            "  material inputs not read yet: {}",
            names.join(", ")
        ));
    }

    if !inventory.other_assets.is_empty() {
        out.push("  assets that are not models:".to_string());
        for path in &inventory.other_assets {
            out.push(format!("    {path}"));
        }
    }
    if !inventory.problems.is_empty() {
        out.push("  problems:".to_string());
        for problem in &inventory.problems {
            out.push(format!("    {problem}"));
        }
    }
    out
}

/// What one sweep has read, by path: a prop placed in several areas and a
/// `.mat` shared by several props are read once for the whole sweep, not
/// once per area. A file that could not be used is kept too, so a missing
/// one is not looked for again.
#[derive(Default)]
struct Cache {
    /// Each model's material names, by install path.
    models: BTreeMap<String, Result<Rc<Vec<String>>, String>>,
    materials: BTreeMap<String, Result<Rc<Material>, String>>,
}

/// Each of `names` as a material, read through `cache` once per path, with
/// a note in `problems` for every file that could not be used (missing from
/// the install, unreadable, or not a `.mat`). A name that is not a material
/// path is skipped. Both the single-area report and the sweep come through
/// here, so the parsing and its words cannot drift apart.
fn materials_by_name(
    files: &dyn Files,
    cache: &mut Cache,
    names: &BTreeSet<String>,
    problems: &mut BTreeSet<String>,
) -> Vec<Rc<Material>> {
    let mut materials = Vec::new();
    for name in names {
        let Some(path) = mat::install_path(name) else {
            continue;
        };
        match cache.material(files, &path) {
            Ok(material) => materials.push(material),
            Err(problem) => {
                problems.insert(problem);
            }
        }
    }
    materials
}

impl Cache {
    /// The material names a model gives, read once per path.
    fn model_names(&mut self, files: &dyn Files, path: &str) -> Result<Rc<Vec<String>>, String> {
        if let Some(read) = self.models.get(path) {
            return read.clone();
        }
        let read = match files.read(path) {
            None => Err(format!("not in the install: {path}")),
            Some(Err(error)) => Err(format!("{path}: {error}")),
            Some(Ok(bytes)) => gr2::materials(&bytes)
                .map(Rc::new)
                .map_err(|error| format!("{path}: {error}")),
        };
        self.models.insert(path.to_string(), read.clone());
        read
    }

    /// A `.mat` at its install path, read once per path.
    fn material(&mut self, files: &dyn Files, path: &str) -> Result<Rc<Material>, String> {
        if let Some(read) = self.materials.get(path) {
            return read.clone();
        }
        let read = match files.read(path) {
            None => Err(format!("not in the install: {path}")),
            Some(Err(error)) => Err(format!("{path}: {error}")),
            Some(Ok(bytes)) => match std::str::from_utf8(&bytes) {
                Ok(text) => Material::read(text)
                    .map(Rc::new)
                    .map_err(|error| format!("{path}: {error}")),
                Err(_) => Err(format!("{path}: the file is not text")),
            },
        };
        self.materials.insert(path.to_string(), read.clone());
        read
    }
}

/// One area's lighting interests, as a sweep finds them.
#[derive(Debug, Clone, PartialEq)]
pub struct Findings {
    pub id: String,
    /// The strings in its settings section.
    pub settings: Vec<String>,
    /// Property ids beyond the four the engine reads.
    pub unknown: Vec<Property>,
    /// Material inputs the reader does not use, by name.
    pub unread: BTreeSet<String>,
    /// Files the sweep could not use.
    pub problems: Vec<String>,
    /// Why the area itself could not be read.
    pub error: Option<String>,
}

impl Findings {
    /// Whether it carries nothing to look at.
    pub fn empty(&self) -> bool {
        self.settings.is_empty() && self.unknown.is_empty() && self.unread.is_empty()
    }
}

/// One area, read for what a lighting model would want: only a model's
/// material names are read, never its vertices or skeleton, because a sweep
/// over every area the game names cannot pay for every vertex to find them.
pub fn findings(files: &dyn Files, area_id: &str) -> Findings {
    findings_with(files, &mut Cache::default(), area_id)
}

/// One area, with `cache` carrying what earlier areas of the same sweep
/// already read.
fn findings_with(files: &dyn Files, cache: &mut Cache, area_id: &str) -> Findings {
    let mut problems: BTreeSet<String> = BTreeSet::new();
    let walk = match walk(files, area_id) {
        Ok(walk) => walk,
        Err(error) => {
            return Findings {
                id: area_id.to_string(),
                settings: Vec::new(),
                unknown: Vec::new(),
                unread: BTreeSet::new(),
                problems: Vec::new(),
                error: Some(error),
            };
        }
    };
    problems.extend(walk.problems.clone());
    let mut names: BTreeSet<String> = BTreeSet::new();
    for path in walk.models.values() {
        match cache.model_names(files, &model_path(path)) {
            Ok(material_names) => names.extend(material_names.iter().cloned()),
            Err(problem) => {
                problems.insert(problem);
            }
        }
    }
    let materials = materials_by_name(files, cache, &names, &mut problems);
    let borrowed: Vec<&Material> = materials.iter().map(|material| material.as_ref()).collect();
    Findings {
        id: area_id.to_string(),
        settings: walk.settings,
        unknown: properties(&walk.rooms.iter().map(Vec::as_slice).collect::<Vec<_>>())
            .into_iter()
            .filter(|property| property.known.is_none())
            .collect(),
        unread: unread_inputs(&borrowed).into_keys().collect(),
        problems: problems.into_iter().collect(),
        error: None,
    }
}

/// Every area `ids` names, read once each: `tor lights --areas`.
#[derive(Debug, Clone, PartialEq)]
pub struct Sweep {
    pub areas: Vec<Findings>,
}

/// Every area `ids` names, sharing one cache: a prop placed in many areas,
/// and a `.mat` many props name, are read once for the whole sweep.
pub fn sweep(files: &dyn Files, ids: &[String]) -> Sweep {
    let mut cache = Cache::default();
    Sweep {
        areas: ids
            .iter()
            .map(|id| findings_with(files, &mut cache, id))
            .collect(),
    }
}

/// `n` and its noun, pluralised.
fn count(n: usize, what: &str) -> String {
    if n == 1 {
        format!("1 {what}")
    } else {
        format!("{n} {what}s")
    }
}

/// The areas in `areas`, the first few named and the rest counted, so a line
/// stays readable however many areas share something.
fn areas_text(areas: &BTreeSet<String>) -> String {
    const SHOWN: usize = 6;
    let mut text = areas
        .iter()
        .take(SHOWN)
        .cloned()
        .collect::<Vec<_>>()
        .join(", ");
    if areas.len() > SHOWN {
        text.push_str(&format!(" and {} more", areas.len() - SHOWN));
    }
    text
}

/// `sweep` as lines for a terminal: what every area carries, then each
/// setting string, unknown property id and unread material input once, with
/// the areas it appears in.
pub fn sweep_report(sweep: &Sweep) -> Vec<String> {
    let read: Vec<&Findings> = sweep.areas.iter().filter(|a| a.error.is_none()).collect();
    let not_read: Vec<&Findings> = sweep.areas.iter().filter(|a| a.error.is_some()).collect();
    let with_settings = read.iter().filter(|a| !a.settings.is_empty()).count();
    let with_unknown = read.iter().filter(|a| !a.unknown.is_empty()).count();
    let with_unread = read.iter().filter(|a| !a.unread.is_empty()).count();
    let mut out = vec![format!(
        "{} swept, {} not read; {with_settings} with settings text, {with_unknown} with property ids the engine does not read, {with_unread} with material inputs it does not read",
        count(read.len(), "area"),
        not_read.len()
    )];

    for area in &read {
        if area.empty() {
            continue;
        }
        out.push(format!(
            "  {}  {}, {}, {}",
            area.id,
            count(area.settings.len(), "setting"),
            count(area.unknown.len(), "unknown id"),
            count(area.unread.len(), "unread input")
        ));
    }
    if with_settings + with_unknown + with_unread == 0 {
        out.push(
            "no area carries anything for lighting: every property id its rooms use is read, every material input is read, and none has settings text"
                .to_string(),
        );
    }

    // Each setting string once, with the areas whose section 3 holds it: a
    // lighting profile shared by many rooms shows as one line.
    let mut settings: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for area in &read {
        for text in &area.settings {
            settings
                .entry(text.clone())
                .or_default()
                .insert(area.id.clone());
        }
    }
    if !settings.is_empty() {
        const SHOWN: usize = 25;
        out.push(String::new());
        out.push(format!(
            "settings text: {}",
            count(settings.len(), "distinct string")
        ));
        for (text, areas) in settings.iter().take(SHOWN) {
            out.push(format!(
                "  {text}  {}: {}",
                count(areas.len(), "area"),
                areas_text(areas)
            ));
        }
        if settings.len() > SHOWN {
            out.push(format!(
                "  and {} more distinct strings (tor lights <area id> shows one area's)",
                settings.len() - SHOWN
            ));
        }
    }

    // Each unknown property id once, with its first area's kind and example.
    let mut unknown: BTreeMap<u32, (BTreeSet<String>, &'static str, String)> = BTreeMap::new();
    for area in &read {
        for property in &area.unknown {
            let entry = unknown
                .entry(property.id)
                .or_insert_with(|| (BTreeSet::new(), property.kind, property.example.clone()));
            entry.0.insert(area.id.clone());
        }
    }
    if !unknown.is_empty() {
        out.push(String::new());
        out.push(format!(
            "property ids the engine does not read: {}",
            count(unknown.len(), "id")
        ));
        for (id, (areas, kind, example)) in &unknown {
            out.push(format!(
                "  id 0x{id:08x} ({kind}) e.g. {example}  {}: {}",
                count(areas.len(), "area"),
                areas_text(areas)
            ));
        }
    }

    // And each unread material input once.
    let mut unread: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for area in &read {
        for name in &area.unread {
            unread
                .entry(name.clone())
                .or_default()
                .insert(area.id.clone());
        }
    }
    if !unread.is_empty() {
        out.push(String::new());
        out.push(format!(
            "material inputs the engine does not read: {}",
            count(unread.len(), "input")
        ));
        for (name, areas) in &unread {
            out.push(format!(
                "  {name}  {}: {}",
                count(areas.len(), "area"),
                areas_text(areas)
            ));
        }
    }

    // Files a read area could not use: a model that would not parse, a
    // material or a `.mat` the install lacks.
    let files_not_read: Vec<String> = sweep
        .areas
        .iter()
        .flat_map(|area| {
            area.problems
                .iter()
                .map(move |problem| format!("{}: {problem}", area.id))
        })
        .collect();
    if !files_not_read.is_empty() {
        out.push(String::new());
        out.push(format!("{} files not read:", files_not_read.len()));
        out.extend(files_not_read.into_iter().map(|line| format!("  {line}")));
    }

    if !not_read.is_empty() {
        out.push(String::new());
        out.push(format!("{} areas not read:", not_read.len()));
        for area in not_read {
            out.push(format!(
                "  {}: {}",
                area.id,
                area.error.as_deref().unwrap_or("unknown error")
            ));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use fmt_swtor::area::Instance;

    fn instance(props: Vec<(u32, Prop)>) -> Instance {
        Instance {
            id: 1,
            asset: 1,
            props,
        }
    }

    /// A model of one quad whose vertices carry a second texture coordinate
    /// set, naming `material`.
    fn model(material: &str) -> gr2::Model {
        use fmt_swtor::gr2::{Mesh, Piece, Vertex};
        let vertex = |x: f32, y: f32| Vertex {
            position: [x, y, 0.0],
            normal: [0.0, 0.0, 1.0],
            uv: [[0.0, 0.0], [0.5, 0.5], [0.0, 0.0]],
            ..Default::default()
        };
        gr2::Model {
            kind: gr2::Kind::Model,
            bounds: Default::default(),
            meshes: vec![Mesh {
                name: "room".into(),
                vertex_size: 28,
                vertices: vec![vertex(0.0, 0.0), vertex(1.0, 0.0), vertex(1.0, 1.0)],
                indices: vec![0, 1, 2],
                pieces: vec![Piece {
                    first_face: 0,
                    faces: 1,
                    material: Some(0),
                    bounds: Default::default(),
                }],
                bones: vec![],
            }],
            materials: vec![material.to_string()],
            skeleton: vec![],
            attachments: vec![],
        }
    }

    #[test]
    fn properties_name_the_known_ids_and_example_the_rest() {
        let rooms = [
            instance(vec![
                (area::POSITION, Prop::Vec3([1.0, 2.0, 3.0])),
                (0xdead_beef, Prop::Vec4([0.5, 0.25, 0.0, 1.0])),
            ]),
            instance(vec![(0xdead_beef, Prop::Vec4([0.5, 0.25, 0.0, 1.0]))]),
        ];
        let found = properties(&[rooms.as_slice()]);
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].known, Some("position"), "known ids come first");
        assert_eq!(found[0].instances, 1);
        assert_eq!(found[1].known, None);
        assert_eq!(found[1].id, 0xdead_beef);
        assert_eq!(found[1].instances, 2, "both instances use it");
        assert_eq!(found[1].rooms, 1, "both are in the one room");
        assert_eq!(found[1].kind, "vec4");
        assert_eq!(found[1].example, "(0.500, 0.250, 0.000, 1.000)");
    }

    #[test]
    fn a_second_coordinate_set_is_counted() {
        let quad = model(r"\art\room");
        assert_eq!(
            uv_sets(&[&quad]),
            UvSets {
                models: 1,
                with_second: 1,
            }
        );
        let mut plain = model(r"\art\room");
        for mesh in &mut plain.meshes {
            for vertex in &mut mesh.vertices {
                vertex.uv = [[0.0, 0.0]; 3];
            }
        }
        assert_eq!(uv_sets(&[&plain]).with_second, 0);
    }

    #[test]
    fn unread_inputs_are_counted_once_per_material() {
        let lightmap = Material::read(
            "<Material><Derived>Uber</Derived>\
             <input><semantic>DiffuseMap</semantic><type>texture</type><value>\\art\\a_d</value></input>\
             <input><semantic>LightmapMap</semantic><type>texture</type><value>\\art\\a_lm</value></input>\
             <input><semantic>LightmapMap</semantic><type>texture</type><value>\\art\\b_lm</value></input>\
             </Material>",
        )
        .unwrap();
        let plain = Material::read(
            "<Material><input><semantic>DiffuseMap</semantic><type>texture</type><value>\\art\\c_d</value></input></Material>",
        )
        .unwrap();
        let unread = unread_inputs(&[&lightmap, &plain]);
        assert_eq!(unread.get("LightmapMap"), Some(&1));
        assert_eq!(unread.len(), 1);
        assert!(!mat::reads_input("LightmapMap"));
        assert!(mat::reads_input("DiffuseMap"));
        assert!(mat::reads_input("palette1Specular"));
    }

    /// An area file of one room and the assets given, with `settings` in
    /// section 3.
    fn area_bytes(assets: &[&str], settings: &[u8]) -> Vec<u8> {
        fn string(out: &mut Vec<u8>, s: &str) {
            out.extend((s.len() as u32 + 1).to_le_bytes());
            out.extend(s.as_bytes());
            out.push(0);
        }
        let mut f = vec![];
        string(&mut f, area::AREA_SIGNATURE);
        let offsets_at = f.len();
        f.extend([0u8; 36]);
        let mut offsets = [0u32; 9];
        offsets[0] = f.len() as u32;
        f.extend(1u32.to_le_bytes());
        string(&mut f, "room_a");
        offsets[1] = f.len() as u32;
        f.extend((assets.len() as u32).to_le_bytes());
        for (index, path) in assets.iter().enumerate() {
            f.extend((index as u64 + 1).to_le_bytes());
            string(&mut f, path);
        }
        offsets[2] = f.len() as u32;
        f.extend(0u32.to_le_bytes());
        offsets[3] = f.len() as u32;
        f.extend(settings);
        for offset in offsets.iter_mut().take(8).skip(4) {
            *offset = f.len() as u32;
        }
        offsets[8] = f.len() as u32;
        f.extend(5u64.to_le_bytes());
        string(&mut f, "test_area");
        for (index, offset) in offsets.iter().enumerate() {
            f[offsets_at + index * 4..offsets_at + index * 4 + 4]
                .copy_from_slice(&offset.to_le_bytes());
        }
        f
    }

    /// A room file placing the given assets with the properties given.
    fn room_bytes(placed: &[(u64, Vec<(u32, Prop)>)]) -> Vec<u8> {
        fn string(out: &mut Vec<u8>, s: &str) {
            out.extend((s.len() as u32 + 1).to_le_bytes());
            out.extend(s.as_bytes());
            out.push(0);
        }
        let mut f = vec![];
        string(&mut f, area::ROOM_SIGNATURE);
        let at = f.len();
        f.extend([0u8; 8]);
        let list = f.len() as u32;
        f.extend((placed.len() as u32).to_le_bytes());
        for (asset, props) in placed {
            f.extend(area::INSTANCE_MARKER.to_le_bytes());
            f.push(0);
            f.extend(9u64.to_le_bytes());
            f.extend(asset.to_le_bytes());
            f.push(0);
            f.extend((props.len() as i32).to_le_bytes());
            let mut body = vec![0u8];
            for (id, value) in props {
                body.push(match value {
                    Prop::Bool(_) => 0,
                    Prop::Int(_) => 1,
                    Prop::Group(_) => 3,
                    Prop::Word(_) => 4,
                    Prop::Long(_) => 5,
                    Prop::Vec3(_) => 6,
                    Prop::Vec4(_) => 7,
                    Prop::Str(_) => 8,
                    Prop::Blob(_) => 9,
                });
                body.extend(id.to_le_bytes());
                match value {
                    Prop::Bool(flag) => body.push(u8::from(*flag)),
                    Prop::Int(number) => body.extend(number.to_le_bytes()),
                    Prop::Group(count) => body.extend(count.to_le_bytes()),
                    Prop::Word(bytes) => body.extend(bytes),
                    Prop::Long(number) => body.extend(number.to_le_bytes()),
                    Prop::Vec3(v) => {
                        for x in v {
                            body.extend(x.to_le_bytes());
                        }
                    }
                    Prop::Vec4(v) => {
                        for x in v {
                            body.extend(x.to_le_bytes());
                        }
                    }
                    Prop::Str(text) => {
                        let units: Vec<u8> =
                            text.encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
                        body.extend((units.len() as u32).to_le_bytes());
                        body.extend(units);
                    }
                    Prop::Blob(bytes) => {
                        body.extend((bytes.len() as u32).to_le_bytes());
                        body.extend(bytes);
                    }
                }
            }
            f.extend((body.len() as u32).to_le_bytes());
            f.extend(&body);
        }
        let next = f.len() as u32;
        f[at..at + 4].copy_from_slice(&list.to_le_bytes());
        f[at + 4..at + 8].copy_from_slice(&next.to_le_bytes());
        f
    }

    struct Map(BTreeMap<String, Vec<u8>>);

    impl Files for Map {
        fn read(&self, path: &str) -> Option<Result<Vec<u8>, String>> {
            self.0.get(path).map(|bytes| Ok(bytes.clone()))
        }
    }

    /// A map that counts each path's reads, so a test can say a file was read
    /// once.
    struct Counting {
        files: BTreeMap<String, Vec<u8>>,
        reads: std::cell::RefCell<BTreeMap<String, usize>>,
    }

    impl Counting {
        fn new(files: BTreeMap<String, Vec<u8>>) -> Self {
            Counting {
                files,
                reads: Default::default(),
            }
        }

        fn reads(&self, path: &str) -> usize {
            self.reads.borrow().get(path).copied().unwrap_or(0)
        }
    }

    impl Files for Counting {
        fn read(&self, path: &str) -> Option<Result<Vec<u8>, String>> {
            *self.reads.borrow_mut().entry(path.to_string()).or_default() += 1;
            self.files.get(path).map(|bytes| Ok(bytes.clone()))
        }
    }

    #[test]
    fn a_sweep_reads_each_model_and_material_once() {
        let files = Counting::new(BTreeMap::from([
            (
                "/resources/world/areas/a1/area.dat".to_string(),
                area_bytes(&[r"\art\room_a.gr2"], b""),
            ),
            (
                "/resources/world/areas/a1/room_a.dat".to_string(),
                room_bytes(&[(1, vec![(area::POSITION, Prop::Vec3([0.0; 3]))])]),
            ),
            (
                "/resources/world/areas/a2/area.dat".to_string(),
                area_bytes(&[r"\art\room_a.gr2"], b""),
            ),
            (
                "/resources/world/areas/a2/room_a.dat".to_string(),
                room_bytes(&[(1, vec![(area::POSITION, Prop::Vec3([0.0; 3]))])]),
            ),
            (
                "/resources/art/room_a.gr2".to_string(),
                model_names_only(r"\art\room_a"),
            ),
            (
                "resources/art/room_a.mat".to_string(),
                b"<Material><input><semantic>LightmapMap</semantic><type>texture</type><value>\\art\\room_a_lm</value></input></Material>"
                    .to_vec(),
            ),
        ]));
        let sweep = sweep(&files, &["a1".to_string(), "a2".to_string()]);
        assert_eq!(sweep.areas.len(), 2);
        // Both areas place the same model, which names the same material:
        // each is read once for the whole sweep.
        assert_eq!(
            files.reads("/resources/art/room_a.gr2"),
            1,
            "the prop is read once however many areas place it"
        );
        assert_eq!(
            files.reads("resources/art/room_a.mat"),
            1,
            "the material is read once however many props name it"
        );
        for area in &sweep.areas {
            assert_eq!(area.unread, BTreeSet::from(["LightmapMap".to_string()]));
        }
    }

    fn one_area_files() -> Map {
        Map(BTreeMap::from([
            (
                "/resources/world/areas/a1/area.dat".to_string(),
                area_bytes(
                    &[r"\art\room_a.gr2", r"\art\light_a.dds"],
                    b"ambient=0.25\0sun=none",
                ),
            ),
            (
                "/resources/world/areas/a1/room_a.dat".to_string(),
                room_bytes(&[(
                    1,
                    vec![
                        (area::POSITION, Prop::Vec3([1.0, 2.0, 3.0])),
                        (0x1234_5678, Prop::Int(3)),
                    ],
                )]),
            ),
        ]))
    }

    #[test]
    fn an_inventory_reads_an_area_and_names_what_it_cannot_use() {
        let files = one_area_files();
        let inventory = inventory(&files, "a1").expect("an inventory");
        assert_eq!(inventory.instances, 1);
        assert_eq!(inventory.other_assets, [r"\art\light_a.dds"]);
        assert_eq!(inventory.settings, ["ambient=0.25", "sun=none"]);
        assert_eq!(inventory.uvs.models, 0);
        // The model this map does not hold is named, not skipped.
        assert!(
            inventory
                .problems
                .iter()
                .any(|p| p.contains(r"not in the install: \art\room_a.gr2")),
            "{:?}",
            inventory.problems
        );
        let unknown = inventory
            .properties
            .iter()
            .find(|p| p.id == 0x1234_5678)
            .expect("the room's own property");
        assert_eq!(unknown.example, "3");
        let lines = report(&inventory).join("\n");
        assert!(lines.contains("ambient=0.25"), "{lines}");
        assert!(lines.contains("sun=none"), "{lines}");
        assert!(lines.contains("id 0x12345678 (int)"), "{lines}");
        assert!(lines.contains("problems:"), "{lines}");
    }

    #[test]
    fn findings_keep_one_areas_settings_and_unknowns() {
        let files = one_area_files();
        let found = findings(&files, "a1");
        assert_eq!(found.id, "a1");
        assert_eq!(found.settings, ["ambient=0.25", "sun=none"]);
        assert_eq!(found.unknown.len(), 1);
        assert_eq!(found.unknown[0].id, 0x1234_5678);
        assert!(found.unread.is_empty(), "this map holds no material");
        assert!(!found.empty());
        assert!(found.error.is_none(), "{:?}", found.error);
        // The model the map lacks is named, not skipped.
        assert!(
            found
                .problems
                .iter()
                .any(|p| p.contains("not in the install: /resources/art/room_a.gr2")),
            "{:?}",
            found.problems
        );

        let missing = findings(&files, "gone");
        assert_eq!(
            missing.error.as_deref(),
            Some("/resources/world/areas/gone/area.dat is not in the install")
        );
        assert!(missing.empty());
    }

    #[test]
    fn a_sweep_names_the_areas_that_carry_something() {
        let unknown = Property {
            id: 0x1234_5678,
            known: None,
            kind: "int",
            instances: 2,
            rooms: 1,
            example: "3".into(),
        };
        let sweep = Sweep {
            areas: vec![
                Findings {
                    id: "a1".into(),
                    settings: vec!["sun=none".into()],
                    unknown: vec![unknown],
                    unread: BTreeSet::from(["LightmapMap".to_string()]),
                    problems: vec!["\\art\\room_a.gr2: short at 0".into()],
                    error: None,
                },
                Findings {
                    id: "a2".into(),
                    settings: Vec::new(),
                    unknown: Vec::new(),
                    unread: BTreeSet::new(),
                    problems: Vec::new(),
                    error: None,
                },
                Findings {
                    id: "a3".into(),
                    settings: Vec::new(),
                    unknown: Vec::new(),
                    unread: BTreeSet::new(),
                    problems: Vec::new(),
                    error: Some("area.dat is not in the install".into()),
                },
            ],
        };
        let lines = sweep_report(&sweep).join("\n");
        assert!(lines.contains("2 areas swept, 1 not read"), "{lines}");
        assert!(lines.contains("1 with settings text"), "{lines}");
        assert!(
            lines.contains("a1  1 setting, 1 unknown id, 1 unread input"),
            "{lines}"
        );
        assert!(
            !lines.contains("  a2"),
            "an area with nothing is not listed: {lines}"
        );
        assert!(
            lines.contains("settings text: 1 distinct string"),
            "{lines}"
        );
        assert!(lines.contains("sun=none  1 area: a1"), "{lines}");
        assert!(
            lines.contains("id 0x12345678 (int) e.g. 3  1 area: a1"),
            "{lines}"
        );
        assert!(lines.contains("LightmapMap  1 area: a1"), "{lines}");
        assert!(
            lines.contains("a3: area.dat is not in the install"),
            "{lines}"
        );
        assert!(lines.contains("1 files not read:"), "{lines}");
        assert!(
            lines.contains("a1: \\art\\room_a.gr2: short at 0"),
            "{lines}"
        );
    }

    /// A `.gr2` whose material name is readable and whose mesh table points
    /// past the end of the file: enough for a sweep, not for a model.
    fn model_names_only(material: &str) -> Vec<u8> {
        let mut f = vec![0u8; 0x70];
        f[0..4].copy_from_slice(b"GAWB");
        f[4..8].copy_from_slice(&4u32.to_le_bytes());
        f[8..12].copy_from_slice(&3u32.to_le_bytes());
        f[0x18..0x1a].copy_from_slice(&1u16.to_le_bytes()); // one mesh
        f[0x1a..0x1c].copy_from_slice(&1u16.to_le_bytes()); // one material
        f[0x54..0x58].copy_from_slice(&0x4000_0000u32.to_le_bytes()); // past the end
        let table = f.len() as u32;
        f[0x58..0x5c].copy_from_slice(&table.to_le_bytes());
        f.extend((table + 4).to_le_bytes());
        f.extend(material.as_bytes());
        f.push(0);
        f
    }

    #[test]
    fn the_sweep_reads_material_names_without_the_models() {
        let files = Map(BTreeMap::from([
            (
                "/resources/world/areas/a1/area.dat".to_string(),
                area_bytes(&[r"\art\room_a.gr2"], b""),
            ),
            (
                "/resources/world/areas/a1/room_a.dat".to_string(),
                room_bytes(&[(
                    1,
                    vec![(area::POSITION, Prop::Vec3([0.0, 0.0, 0.0]))],
                )]),
            ),
            (
                "/resources/art/room_a.gr2".to_string(),
                model_names_only(r"\art\room_a"),
            ),
            (
                "resources/art/room_a.mat".to_string(),
                b"<Material><input><semantic>LightmapMap</semantic><type>texture</type><value>\\art\\room_a_lm</value></input></Material>"
                    .to_vec(),
            ),
        ]));
        // The material's name is all a sweep needs, and its model's vertices
        // are never read: this file's mesh table cannot be parsed at all.
        let found = findings(&files, "a1");
        assert_eq!(found.unread, BTreeSet::from(["LightmapMap".to_string()]));
        assert!(found.problems.is_empty(), "{:?}", found.problems);
        // The single-area report does read the model, and says why it could
        // not.
        let inventory = inventory(&files, "a1").expect("the area reads");
        assert_eq!(inventory.uvs.models, 0);
        assert!(
            inventory
                .problems
                .iter()
                .any(|p| p.contains(r"\art\room_a.gr2")),
            "{:?}",
            inventory.problems
        );
    }

    #[test]
    fn a_sweep_with_nothing_to_show_says_so() {
        let lines = sweep_report(&Sweep { areas: Vec::new() }).join("\n");
        assert!(lines.contains("0 areas swept, 0 not read"), "{lines}");
        assert!(
            lines.contains("no area carries anything for lighting"),
            "{lines}"
        );
    }

    #[test]
    fn a_material_is_parsed_once_and_a_missing_one_is_named() {
        let files = Map(BTreeMap::from([(
            "resources/art/room_a.mat".to_string(),
            b"<Material><input><semantic>DiffuseMap</semantic><type>texture</type><value>\\art\\room_a_d</value></input>\
              <input><semantic>LightmapMap</semantic><type>texture</type><value>\\art\\room_a_lm</value></input></Material>"
                .to_vec(),
        )]));
        let mut cache = Cache::default();
        let names = BTreeSet::from([r"\art\room_a".to_string(), r"\art\gone".to_string()]);
        let mut problems = BTreeSet::new();
        let materials = materials_by_name(&files, &mut cache, &names, &mut problems);
        assert_eq!(materials.len(), 1);
        let borrowed: Vec<&Material> = materials.iter().map(|m| m.as_ref()).collect();
        assert_eq!(unread_inputs(&borrowed).get("LightmapMap"), Some(&1));
        assert_eq!(
            problems.into_iter().collect::<Vec<_>>(),
            ["not in the install: resources/art/gone.mat"]
        );
        // The same path asked for again is the same parse, not a new one.
        let again = cache
            .material(&files, "resources/art/room_a.mat")
            .expect("cached");
        assert!(Rc::ptr_eq(&again, &materials[0]));
    }

    #[test]
    fn a_missing_area_says_so_rather_than_guessing() {
        let files = Map(BTreeMap::new());
        assert_eq!(
            inventory(&files, "nope").unwrap_err(),
            "/resources/world/areas/nope/area.dat is not in the install"
        );
    }
}
