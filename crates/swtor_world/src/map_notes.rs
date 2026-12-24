//! An area's map notes: the icons SWTOR's area map and minimap draw.
//!
//! Each area's `mapnotes.not` places notes: a position, the map pages it
//! shows on (`mpnMapTags`) and a template, an `mpn.*` record. The record
//! names the icon (`MapIcon`'s frame: `Taxi`, `BindPoint`, `Vendor`,
//! `QuestCircle`, `DefaultMapLink`…), whether the note is hidden, and for a
//! taxi pad its terminal. A mission's own notes live in a folder named after
//! the mission: `mpn.location.tython.class.jedi_knight.attack_of_the_flesh_raiders.*`
//! belong to `qst.location.tython.class.jedi_knight.attack_of_the_flesh_raiders`.
//! Which of a mission's notes the game shows at which step is the server's
//! to say; the client data holds no link from a step to its notes.

use fmt_swtor::gom::known::MapNoteRecord;

use crate::catalog::{PrototypeCatalog, as_id, field};

/// The field of a taxi pad's `mpn.*` record naming its `tax.*` terminal.
const MPN_TAXI: u64 = 0x4000_0030_6768_8080;
/// A record's number for the thing it marks (`mpnMetadataInt`): an
/// elevator's note holds the elevator's package id (`wnkPackageID`).
const MPN_METADATA_INT: u64 = 0x4000_0030_6768_8082;
/// A record's id for the thing it marks (`mpnMetadataID`): an elevator's
/// note holds the instance id of the floor panel it stands beside.
const MPN_METADATA_ID: u64 = 0x4000_0030_6768_8083;
/// A record's localized strings: a map whose entry holds the string id
/// ([`STRING_ID`]) in the table it names (`str.mpn`).
const STRINGS: u64 = 0x4000_0013_a787_ee87;
const STRING_ID: u64 = 0x4000_0011_5ce8_7488;

/// One note an area places.
#[derive(Debug, Clone, PartialEq)]
pub struct AreaNote {
    /// The note's own id in `mapnotes.not`.
    pub id: u64,
    /// Where it is, in metres (the viewer's world space).
    pub at: [f32; 3],
    /// The map page it belongs to (`ParentMapTag`), lower case
    /// (`map_tython_overworld`); a pad two pages share names both.
    pub pages: Vec<String>,
    /// Its template, `mpn.location.tython.taxi.jeditemple`.
    pub record: String,
    /// The icon its record names (`MapIcon`'s frame), empty when none.
    pub icon: String,
    /// The record says not to draw it, or not on the minimap.
    pub hidden: bool,
    pub hidden_on_minimap: bool,
    /// An arrow points to it from the minimap's edge when off the map.
    pub offmap_arrow: bool,
    /// Shown only as a mission's breadcrumb (`ShowQuestBreadcrumbOnly`):
    /// the cave and tunnel links a mission sends the player through.
    pub breadcrumb_only: bool,
    /// Excluded from mission breadcrumb highlighting (`DoNotBreadcrumb`).
    pub do_not_breadcrumb: bool,
    /// Drawn ghosted when on another elevation (`ShowGhosted`).
    pub show_ghosted: bool,
    /// Yaw rotation around Y in degrees (`mpnRotation[1]`).
    pub rotation_y: f32,
    /// Its own text (`str.mpn`): an area label's name ("The Gnarls").
    pub text: Option<String>,
    /// A taxi pad's terminal (`tax.*` record id).
    pub taxi: Option<u64>,
    /// The area whose map a map link opens (`mapLinkAreaId`). A map link
    /// is an arrow on the map window that opens another map page, such as
    /// a building's interior. It is not a travel destination: the area is
    /// usually the note's own area, and copies of a planet keep the
    /// original planet's id here.
    pub link_area: Option<u64>,
    /// The map page a map link opens (`mapLinkMapNameSId`), as a page id.
    pub link_map: Option<u64>,
    /// The record's number for what it marks (`mpnMetadataInt`). An
    /// elevator's note (icon `Wonkavator`) holds the elevator's package id.
    pub metadata_int: Option<i64>,
    /// The record's id for what it marks (`mpnMetadataID`). An elevator's
    /// note holds the instance id of the floor panel it stands beside.
    pub metadata_id: Option<u64>,
}

impl AreaNote {
    /// Whether the note shows on a page answering to `tags` (its name and
    /// map tags, lower case).
    pub fn on_page(&self, tags: &[String]) -> bool {
        self.pages.iter().any(|p| tags.contains(p))
    }

    /// The mission this note would be a mission's note of (see
    /// [`mission_of`]).
    pub fn mission(&self) -> Option<String> {
        mission_of(&self.record)
    }

    /// The record's last word: `taxi_breadcrumb`, `flesh_raider_hunters`.
    pub fn stem(&self) -> &str {
        self.record.rsplit('.').next().unwrap_or(&self.record)
    }

    /// The class a class mission's note is for, as the data names classes
    /// (`jedi_knight`, `jedi_wizard` for the Consular, `sith_sorcerer` for
    /// the Inquisitor): `mpn.location.<planet>.class.<class>.…`.
    pub fn class(&self) -> Option<&str> {
        let mut parts = self.record.split('.');
        parts.find(|p| *p == "class")?;
        parts.next()
    }
}

/// The folder name the data files a class's notes under, from a player
/// class or origin name: the Consular's are `jedi_wizard`, the
/// Inquisitor's `sith_sorcerer`, the Agent's `spy`.
pub fn class_folder(class: &str) -> &str {
    match class {
        "jedi_consular" | "consular" => "jedi_wizard",
        "sith_inquisitor" | "inquisitor" => "sith_sorcerer",
        "imperial_agent" | "agent" => "spy",
        other => other,
    }
}

/// The `mpn.*` record a note's template file names:
/// `\server\mpn\location\tython\taxi\jeditemple.mpn` is
/// `mpn.location.tython.taxi.jeditemple`.
pub fn template_record(template: &str) -> Option<String> {
    let path = template.replace('\\', "/").to_ascii_lowercase();
    let rest = path.trim_start_matches('/').strip_prefix("server/mpn/")?;
    let stem = rest.strip_suffix(".mpn")?;
    Some(format!("mpn.{}", stem.replace('/', ".")))
}

/// The mission a note's record would belong to: the record's folder, as a
/// `qst.` name. Only a folder that is a mission's (one the install's
/// missions name) makes the note a mission's; taxi pads, ambient links and
/// bind points sit in folders no mission is named after.
pub fn mission_of(record: &str) -> Option<String> {
    let rest = record.strip_prefix("mpn.")?;
    let (folder, _) = rest.rsplit_once('.')?;
    Some(format!("qst.{folder}"))
}

/// Every note `area_id`'s `mapnotes.not` places, with its template's icon.
/// An area with no notes, or whose file does not read, has none.
pub fn load(
    install: &tor_vfs::Install,
    catalog: &PrototypeCatalog,
    area_id: &str,
) -> Vec<AreaNote> {
    let path = format!("{}/mapnotes.not", crate::areas::area_folder(area_id));
    let Some(Ok(bytes)) = install.read(&path) else {
        return Vec::new();
    };
    let Ok(notes) = fmt_swtor::mapnotes::read(&bytes) else {
        return Vec::new();
    };
    let texts = mpn_texts(install);
    let mut out = Vec::with_capacity(notes.len());
    for note in &notes {
        let (Some(at), Some(template)) = (note.position, note.template_fqn.as_deref()) else {
            continue;
        };
        let Some(record) = template_record(template) else {
            continue;
        };
        let fields = catalog.fields_by_name(install, &record).ok();
        let mpn = fields
            .as_ref()
            .map(MapNoteRecord::from_fields)
            .unwrap_or_default();
        let taxi = fields
            .as_ref()
            .and_then(|f| field(f, MPN_TAXI))
            .and_then(as_id);
        // The page a note belongs to is its parent tag (stripping any
        // `.submap_*` suffix so submap-qualified tags still match the page).
        // When `ParentMapTag` is absent, fall back to `mpnMapTags`.
        let parse_tags = |raw: &str| {
            raw.split(',')
                .map(|t| {
                    t.trim()
                        .split('.')
                        .next()
                        .unwrap_or("")
                        .to_ascii_lowercase()
                })
                .filter(|t| !t.is_empty())
                .collect::<Vec<String>>()
        };
        let mut pages: Vec<String> = note
            .parent_map_tag
            .as_deref()
            .map(parse_tags)
            .unwrap_or_default();
        if pages.is_empty() {
            for tag in &note.map_tags {
                pages.extend(parse_tags(tag));
            }
        }
        pages.sort();
        pages.dedup();
        let m = crate::spawners::GR2_TO_METRES;
        out.push(AreaNote {
            id: note.id,
            at: [at[0] * m, at[1] * m, at[2] * m],
            pages,
            record,
            icon: mpn.icon_asset.unwrap_or_default(),
            hidden: mpn.hidden,
            hidden_on_minimap: mpn.hidden_on_minimap,
            offmap_arrow: note.show_offmap_arrow,
            breadcrumb_only: note.show_quest_breadcrumb_only,
            do_not_breadcrumb: note.do_not_breadcrumb,
            show_ghosted: note.show_ghosted,
            rotation_y: note.rotation.map_or(0.0, |r| r[1]),
            text: fields
                .as_ref()
                .and_then(string_id)
                .and_then(|id| texts.get(&id).cloned()),
            taxi,
            link_area: mpn.link_area_id,
            link_map: mpn.link_map,
            metadata_int: fields
                .as_ref()
                .and_then(|f| match field(f, MPN_METADATA_INT) {
                    Some(fmt_swtor::gom::fields::Value::Int(n)) => Some(*n),
                    _ => None,
                }),
            metadata_id: fields
                .as_ref()
                .and_then(|f| field(f, MPN_METADATA_ID))
                .and_then(as_id),
        });
    }
    out
}

/// The `str.mpn` id a record's strings name.
fn string_id(fields: &fmt_swtor::gom::fields::Fields) -> Option<u64> {
    use fmt_swtor::gom::fields::Value;
    let Value::Map(entries) = &field(fields, STRINGS)? else {
        return None;
    };
    entries.iter().find_map(|(_, v)| match v {
        Value::Object(inner) => {
            inner
                .iter()
                .find(|f| f.id == STRING_ID)
                .and_then(|f| match f.value {
                    Value::Int(id) => Some(id as u64),
                    _ => None,
                })
        }
        _ => None,
    })
}

/// The `str.mpn` table, by entry id (English).
fn mpn_texts(install: &tor_vfs::Install) -> std::collections::HashMap<u64, String> {
    let Some(Ok(bytes)) = install.read(&fmt_swtor::stb::path("en-us", "mpn")) else {
        return Default::default();
    };
    fmt_swtor::stb::read(&bytes)
        .map(|entries| {
            entries
                .into_iter()
                .filter(|e| !e.text.trim().is_empty())
                .map(|e| (e.id, e.text.trim().to_string()))
                .collect()
        })
        .unwrap_or_default()
}

/// The words of a name or a line, lower case, each cut to its stem, with
/// the little words dropped: "Secure the Gnarls Cavern" is
/// `secure gnarl cave`, `flesh_raider_hunters` `flesh raider hunter`.
pub fn words(text: &str) -> Vec<String> {
    const LITTLE: [&str; 14] = [
        "the", "a", "an", "to", "of", "in", "on", "at", "and", "for", "with", "your", "by", "from",
    ];
    text.split(|c: char| !c.is_ascii_alphanumeric())
        .map(str::to_ascii_lowercase)
        .filter(|w| w.len() > 1 && !LITTLE.contains(&w.as_str()))
        .map(|w| stem(&w))
        .collect()
}

/// A word's stem: plurals and the usual endings off, and the few words a
/// note and its task line spell differently ("taxi", "speeder", "shuttle")
/// brought together.
fn stem(word: &str) -> String {
    let w = match word {
        "speeder" | "shuttle" | "transport" | "taxi" => return "taxi".into(),
        "cavern" | "caves" => return "cave".into(),
        _ => word,
    };
    for end in ["ies", "es", "s"] {
        if let Some(cut) = w.strip_suffix(end)
            && cut.len() >= 3
        {
            return if end == "ies" {
                format!("{cut}y")
            } else {
                cut.to_string()
            };
        }
    }
    w.to_string()
}

/// How well a mission note fits a task line: the words they share. A
/// note whose name shares a word with the line ("flesh_raider_hunters" and
/// "Defeat Flesh Raiders", "taxi_breadcrumb" and "Take a Speeder to the
/// Gnarls") is the task's; `instance_*` notes are the doors to its
/// interiors and fit whichever step goes there.
pub fn fits(note_stem: &str, task_line: &str) -> usize {
    let line = words(task_line);
    words(note_stem)
        .iter()
        .filter(|w| !matches!(w.as_str(), "instance" | "inst" | "breadcrumb" | "mpn"))
        .filter(|w| line.contains(w))
        .count()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_template_names_its_record() {
        assert_eq!(
            template_record(r"\server\mpn\location\tython\taxi\jeditemple.mpn").as_deref(),
            Some("mpn.location.tython.taxi.jeditemple")
        );
        assert_eq!(template_record("/server/foo/bar.txt"), None);
    }

    #[test]
    fn mission_notes_belong_to_their_folders_mission() {
        assert_eq!(
            mission_of(
                "mpn.location.tython.class.jedi_knight.attack_of_the_flesh_raiders.taxi_breadcrumb"
            )
            .as_deref(),
            Some("qst.location.tython.class.jedi_knight.attack_of_the_flesh_raiders")
        );
        assert_eq!(
            mission_of("mpn.location.tython.taxi.jeditemple").as_deref(),
            Some("qst.location.tython.taxi")
        );
        assert_eq!(mission_of("jeditemple"), None);
    }

    #[test]
    fn class_notes_name_their_class() {
        let mut note = AreaNote {
            id: 1,
            at: [0.0; 3],
            pages: vec![],
            record: "mpn.location.tython.class.jedi_wizard.multi.instance_yuon_quarters".into(),
            icon: "DefaultMapLink".into(),
            hidden: false,
            hidden_on_minimap: false,
            offmap_arrow: false,
            breadcrumb_only: false,
            do_not_breadcrumb: false,
            show_ghosted: false,
            rotation_y: 0.0,
            text: None,
            taxi: None,
            link_area: None,
            link_map: None,
            metadata_int: None,
            metadata_id: None,
        };
        assert_eq!(note.class(), Some("jedi_wizard"));
        assert_eq!(class_folder("jedi_consular"), "jedi_wizard");
        note.record = "mpn.location.tython.taxi.jeditemple".into();
        assert_eq!(note.class(), None);
    }

    #[test]
    fn notes_fit_the_task_lines_they_share_words_with() {
        assert!(fits("flesh_raider_hunters", "Defeat Flesh Raiders") >= 2);
        assert!(fits("taxi_breadcrumb", "Take a Speeder to the Gnarls") >= 1);
        assert!(fits("secure_gnarls_cave_tunnel", "Secure the Gnarls Cavern") >= 3);
        assert_eq!(fits("taxi_breadcrumb", "Speak to Derrin Weller"), 0);
        assert_eq!(fits("instance_cave", "Speak to Derrin Weller"), 0);
    }
}
