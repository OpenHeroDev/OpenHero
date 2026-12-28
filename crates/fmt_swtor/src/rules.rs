//! Parsers for `/resources/art/dynamic/` rule, color-scheme, and character
//! specification files (`testrules.rul`, `colorscheme/index.xml`, `spec/*.dyc`).

use std::collections::{BTreeMap, HashMap, HashSet};

use crate::appearance::Outfit;
use crate::mat::{Element, decode_text, read_xml};

// ---------------------------------------------------------------------------
// testrules.rul
// ---------------------------------------------------------------------------

/// One `<Rule>` entry from `testrules.rul` hiding a slot or attachment when
/// any tag in `tags` is active.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RuleEntry {
    pub slot: String,
    pub attachment_name: Option<String>,
    pub archetype: Option<String>,
    pub tags: Vec<String>,
}

/// One `<TagExclusion>` entry from `testrules.rul` suppressing `excluded_tag`
/// when any tag in `tags` is active.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TagExclusion {
    pub excluded_tag: String,
    pub tags: Vec<String>,
}

/// One `<Group>` macro expansion from `testrules.rul`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TagGroup {
    pub name: String,
    pub tags: Vec<String>,
}

/// Result of evaluating [`TestRules`] against a character's active tags.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RulesEvaluation {
    pub effective_tags: HashSet<String>,
    pub excluded_tags: HashSet<String>,
    pub hidden_slots: HashSet<String>,
    pub hidden_attachments: HashSet<(String, String)>,
}

impl RulesEvaluation {
    pub fn is_slot_hidden(&self, slot: &str) -> bool {
        self.hidden_slots.contains(&slot.to_ascii_lowercase())
    }

    pub fn is_attachment_hidden(&self, slot: &str, attachment_name: &str) -> bool {
        self.hidden_attachments.contains(&(
            slot.to_ascii_lowercase(),
            attachment_name.to_ascii_lowercase(),
        ))
    }
}

/// Parsed `/resources/art/dynamic/testrules.rul`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TestRules {
    pub rules: Vec<RuleEntry>,
    pub exclusions: Vec<TagExclusion>,
    pub groups: HashMap<String, Vec<String>>,
}

fn split_tags(raw: &str) -> Vec<String> {
    raw.split(',')
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .collect()
}

fn attr_ci<'a>(el: &'a Element, key: &str) -> Option<&'a str> {
    el.attributes
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(key))
        .map(|(_, v)| v.as_str())
}

impl TestRules {
    /// Parse raw XML bytes of `testrules.rul`.
    pub fn parse(bytes: &[u8]) -> Result<Self, String> {
        let text = decode_text(bytes).map_err(|e| e.to_string())?;
        let root = read_xml(&text).map_err(|e| e.to_string())?;
        Ok(Self::from_element(&root))
    }

    /// Build from an already-parsed XML root element.
    pub fn from_element(root: &Element) -> Self {
        let mut out = Self::default();
        for child in &root.children {
            let name = child.name.to_ascii_lowercase();
            match name.as_str() {
                "rule" => {
                    let Some(slot) = attr_ci(child, "Slot").map(|s| s.trim().to_ascii_lowercase())
                    else {
                        continue;
                    };
                    let attachment_name = attr_ci(child, "AttachmentName")
                        .map(|s| s.trim().to_ascii_lowercase())
                        .filter(|s| !s.is_empty());
                    let archetype = attr_ci(child, "Archetype")
                        .map(|s| s.trim().to_ascii_lowercase())
                        .filter(|s| !s.is_empty());
                    let tags = attr_ci(child, "Tags").map(split_tags).unwrap_or_default();
                    out.rules.push(RuleEntry {
                        slot,
                        attachment_name,
                        archetype,
                        tags,
                    });
                }
                "tagexclusion" => {
                    let Some(excluded_tag) = attr_ci(child, "ExcludedTag")
                        .map(|s| s.trim().to_ascii_lowercase())
                        .filter(|s| !s.is_empty())
                    else {
                        continue;
                    };
                    let tags = attr_ci(child, "Tags").map(split_tags).unwrap_or_default();
                    out.exclusions.push(TagExclusion { excluded_tag, tags });
                }
                "group" => {
                    let Some(group_name) = attr_ci(child, "Name")
                        .map(|s| s.trim().to_ascii_lowercase())
                        .filter(|s| !s.is_empty())
                    else {
                        continue;
                    };
                    let tags = attr_ci(child, "Tags").map(split_tags).unwrap_or_default();
                    out.groups.entry(group_name).or_default().extend(tags);
                }
                _ => {}
            }
        }
        out
    }

    /// Expand a tag or group name into all concrete tags (including the input
    /// name itself). Guards against cycles in group definitions.
    pub fn expand_tag(&self, tag: &str) -> Vec<String> {
        let mut seen = HashSet::new();
        let mut stack = vec![tag.trim().to_ascii_lowercase()];
        let mut out = Vec::new();
        while let Some(cur) = stack.pop() {
            if cur.is_empty() || !seen.insert(cur.clone()) {
                continue;
            }
            out.push(cur.clone());
            if let Some(members) = self.groups.get(&cur) {
                for m in members {
                    stack.push(m.clone());
                }
            }
        }
        out
    }

    /// Evaluate exclusions and hide rules for a character's collected tags
    /// (species, archetype, slot art names, attachment names, and explicit asset tags).
    pub fn evaluate(
        &self,
        initial_tags: &HashSet<String>,
        archetype: Option<&str>,
    ) -> RulesEvaluation {
        let mut active: HashSet<String> = initial_tags
            .iter()
            .map(|t| t.trim().to_ascii_lowercase())
            .filter(|t| !t.is_empty())
            .collect();

        // Also include group names whenever any member tag of that group is active.
        let mut changed = true;
        while changed {
            changed = false;
            for (group, members) in &self.groups {
                if !active.contains(group) && members.iter().any(|m| active.contains(m)) {
                    active.insert(group.clone());
                    changed = true;
                }
            }
        }

        // A tag is excluded when any of its exclusion's tags is worn. The
        // exclusions all look at the tags as worn, not at each other.
        let none = HashSet::new();
        let excluded_tags: HashSet<String> = self
            .exclusions
            .iter()
            .filter(|ex| self.any_tag_worn(&ex.tags, &active, &none))
            .map(|ex| ex.excluded_tag.clone())
            .collect();
        active.retain(|tag| !excluded_tags.contains(tag));

        // Evaluate hide rules against the surviving active tags.
        let archetype_norm = archetype.map(|s| s.trim().to_ascii_lowercase());
        let mut hidden_slots = HashSet::new();
        let mut hidden_attachments = HashSet::new();

        for rule in &self.rules {
            if let Some(req_arch) = &rule.archetype
                && archetype_norm.as_deref() != Some(req_arch.as_str())
                && !active.contains(req_arch)
            {
                continue;
            }
            if !self.any_tag_worn(&rule.tags, &active, &excluded_tags) {
                continue;
            }
            match &rule.attachment_name {
                None => {
                    hidden_slots.insert(rule.slot.clone());
                }
                Some(att) => {
                    for expanded in self.expand_tag(att) {
                        hidden_attachments.insert((rule.slot.clone(), expanded));
                    }
                }
            }
        }

        RulesEvaluation {
            effective_tags: active,
            excluded_tags,
            hidden_slots,
            hidden_attachments,
        }
    }

    /// Whether any of `tags` is worn, by its own name or through a member of
    /// the group it names. An excluded tag never counts, not even through
    /// its members.
    fn any_tag_worn(
        &self,
        tags: &[String],
        active: &HashSet<String>,
        excluded: &HashSet<String>,
    ) -> bool {
        tags.iter().any(|tag| {
            !excluded.contains(tag) && self.expand_tag(tag).iter().any(|t| active.contains(t))
        })
    }

    /// Takes the pieces the rules hide out of a look, as a closed helmet
    /// does with the hair and the face under it. The tags are the words of
    /// the worn models' file names (`face_gehelmet170_bfn_…` wears
    /// `gehelmet170`), and a rule names a file by its first word, the slot,
    /// and its last, the attachment. An archetype rule only takes a file
    /// that names the archetype.
    pub fn hide_pieces(&self, outfit: &mut Outfit) {
        let worn: HashSet<String> = outfit
            .parts
            .iter()
            .flat_map(|part| std::iter::once(&part.mesh).chain(&part.attachments))
            .flat_map(|file| file_words(file))
            .collect();
        let eval = self.evaluate(&worn, None);
        let hidden = |file: &str| {
            let words = file_words(file);
            let (Some(raw_slot), Some(last)) = (words.first(), words.last()) else {
                return false;
            };
            let slot = if raw_slot == "facialhair" {
                "facehair"
            } else {
                raw_slot.as_str()
            };
            if words.starts_with(&["face".to_string(), "forceshow".to_string()]) {
                return false;
            }
            self.rules.iter().any(|rule| {
                rule.slot == slot
                    && rule.archetype.as_ref().is_none_or(|a| words.contains(a))
                    && rule
                        .attachment_name
                        .as_ref()
                        .is_none_or(|name| self.expand_tag(name).contains(last))
                    && self.any_tag_worn(&rule.tags, &eval.effective_tags, &eval.excluded_tags)
            })
        };
        outfit.parts.retain_mut(|part| {
            let had_mesh = !part.mesh.is_empty();
            let had_pieces = !part.attachments.is_empty();
            part.attachments.retain(|file| !hidden(file));
            if had_mesh && hidden(&part.mesh) {
                part.mesh.clear();
            }
            // A part that named nothing to begin with is not ours to drop.
            !part.mesh.is_empty() || !part.attachments.is_empty() || !(had_mesh || had_pieces)
        });
    }
}

/// The lower-case words of a model's file name, without its folder and
/// extension: the tags `testrules.rul` knows it by.
pub fn file_words(path: &str) -> Vec<String> {
    let file = path.rsplit(['/', '\\']).next().unwrap_or(path);
    let stem = file.split('.').next().unwrap_or(file);
    stem.split('_')
        .filter(|word| !word.is_empty())
        .map(str::to_ascii_lowercase)
        .collect()
}

/// Convenience helper matching [`TestRules::parse`].
pub fn parse_test_rules(bytes: &[u8]) -> Result<TestRules, String> {
    TestRules::parse(bytes)
}

// ---------------------------------------------------------------------------
// colorscheme/index.xml
// ---------------------------------------------------------------------------

/// One per-slot primary/secondary hue override inside a [`ColorScheme`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ColorSchemeSlot {
    pub slot: String,
    pub primary: Option<u32>,
    pub secondary: Option<u32>,
}

/// One `<Asset>` color-scheme entry from `/resources/art/dynamic/colorscheme/index.xml`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ColorScheme {
    pub asset_id: u32,
    pub guid: u32,
    pub art_name: String,
    pub name: String,
    pub slots: Vec<ColorSchemeSlot>,
}

impl ColorScheme {
    /// Look up the hue entry for a given appearance slot (`"chest"`, `"boot"`, etc.).
    pub fn slot(&self, name: &str) -> Option<&ColorSchemeSlot> {
        self.slots
            .iter()
            .find(|s| s.slot.eq_ignore_ascii_case(name))
    }
}

/// Indexed collection of all color schemes from `colorscheme/index.xml`.
#[derive(Debug, Clone, Default)]
pub struct ColorSchemeIndex {
    pub schemes: Vec<ColorScheme>,
    by_guid: HashMap<u32, usize>,
    by_asset_id: HashMap<u32, usize>,
    by_name: HashMap<String, usize>,
}

impl ColorSchemeIndex {
    /// Parse `/resources/art/dynamic/colorscheme/index.xml` using a single-pass
    /// streaming scanner (avoids retaining a multi-megabyte XML DOM).
    pub fn parse(bytes: &[u8]) -> Self {
        let Ok(text) = decode_text(bytes) else {
            return Self::default();
        };
        Self::parse_str(&text)
    }

    pub fn parse_str(text: &str) -> Self {
        let mut schemes = Vec::new();
        let mut by_guid = HashMap::new();
        let mut by_asset_id = HashMap::new();
        let mut by_name = HashMap::new();

        let mut pos = 0;
        while let Some(rel_start) = text[pos..].find("<Asset>") {
            let start = pos + rel_start + "<Asset>".len();
            let Some(rel_end) = text[start..].find("</Asset>") else {
                break;
            };
            let block = &text[start..start + rel_end];
            pos = start + rel_end + "</Asset>".len();

            let asset_id = extract_tag_text(block, "ID")
                .and_then(|s| s.trim().parse::<u32>().ok())
                .unwrap_or(0);
            let art_name = extract_tag_text(block, "ArtName")
                .map(unescape_xml)
                .unwrap_or_default();

            let mut guid = asset_id;
            let mut name = String::new();
            let mut slots = Vec::new();

            if let Some(cs_start) = block.find("<ColorScheme") {
                let cs_body = match block[cs_start..].find("</ColorScheme>") {
                    Some(cs_end) => &block[cs_start..cs_start + cs_end],
                    None => &block[cs_start..],
                };
                if let Some(g) =
                    extract_tag_text(cs_body, "Guid").and_then(|s| s.trim().parse::<u32>().ok())
                {
                    guid = g;
                }
                if let Some(n) = extract_tag_text(cs_body, "Name") {
                    name = unescape_xml(n);
                }
                let mut spos = 0;
                while let Some(rel_slot) = cs_body[spos..].find("<slot") {
                    let s_start = spos + rel_slot + "<slot".len();
                    let Some(rel_gt) = cs_body[s_start..].find('>') else {
                        break;
                    };
                    let attrs = &cs_body[s_start..s_start + rel_gt];
                    spos = s_start + rel_gt + 1;

                    let Some(slot_name) = extract_attr(attrs, "name") else {
                        continue;
                    };
                    let primary = extract_attr(attrs, "primary").and_then(parse_hue_id);
                    let secondary = extract_attr(attrs, "secondary").and_then(parse_hue_id);
                    slots.push(ColorSchemeSlot {
                        slot: slot_name.to_ascii_lowercase(),
                        primary,
                        secondary,
                    });
                }
            }

            if guid == 0 && asset_id == 0 && name.is_empty() && art_name.is_empty() {
                continue;
            }
            if name.is_empty() {
                name = art_name.clone();
            }

            let idx = schemes.len();
            if guid != 0 {
                by_guid.entry(guid).or_insert(idx);
            }
            if asset_id != 0 {
                by_asset_id.entry(asset_id).or_insert(idx);
            }
            if !name.is_empty() {
                by_name.entry(name.to_ascii_lowercase()).or_insert(idx);
            }
            if !art_name.is_empty() {
                by_name.entry(art_name.to_ascii_lowercase()).or_insert(idx);
            }
            schemes.push(ColorScheme {
                asset_id,
                guid,
                art_name,
                name,
                slots,
            });
        }

        Self {
            schemes,
            by_guid,
            by_asset_id,
            by_name,
        }
    }

    /// Look up a color scheme by `<Guid>` or `<ID>`.
    pub fn get(&self, id: u32) -> Option<&ColorScheme> {
        self.by_guid
            .get(&id)
            .or_else(|| self.by_asset_id.get(&id))
            .and_then(|&idx| self.schemes.get(idx))
    }

    /// Look up a color scheme by `<Name>` or `<ArtName>` (case-insensitive).
    pub fn get_by_name(&self, name: &str) -> Option<&ColorScheme> {
        self.by_name
            .get(&name.trim().to_ascii_lowercase())
            .and_then(|&idx| self.schemes.get(idx))
    }
}

/// Convenience helper matching [`ColorSchemeIndex::parse`].
pub fn parse_color_scheme_index(bytes: &[u8]) -> ColorSchemeIndex {
    ColorSchemeIndex::parse(bytes)
}

fn parse_hue_id(raw: &str) -> Option<u32> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed == "-1" || trimmed == "0" {
        return None;
    }
    if let Ok(u) = trimmed.parse::<u32>() {
        return (u != 0).then_some(u);
    }
    trimmed
        .parse::<i64>()
        .ok()
        .filter(|&v| v > 0)
        .map(|v| v as u32)
}

fn extract_tag_text<'a>(haystack: &'a str, tag: &str) -> Option<&'a str> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let start = haystack.find(&open)? + open.len();
    let end = haystack[start..].find(&close)?;
    Some(haystack[start..start + end].trim())
}

fn extract_attr<'a>(attrs: &'a str, key: &str) -> Option<&'a str> {
    let mut rest = attrs;
    while let Some(pos) = rest.find(key) {
        let before_ok = pos == 0 || rest.as_bytes()[pos - 1].is_ascii_whitespace();
        let after = &rest[pos + key.len()..];
        let trimmed = after.trim_start();
        if before_ok && let Some(eq_rest) = trimmed.strip_prefix('=') {
            let eq_rest = eq_rest.trim_start();
            let quote = eq_rest.as_bytes().first().copied()?;
            if quote == b'"' || quote == b'\'' {
                let inner = &eq_rest[1..];
                let end = inner.find(quote as char)?;
                return Some(&inner[..end]);
            }
        }
        rest = &rest[pos + key.len()..];
    }
    None
}

fn unescape_xml(raw: &str) -> String {
    if !raw.contains('&') {
        return raw.trim().to_string();
    }
    raw.trim()
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
}

// ---------------------------------------------------------------------------
// spec/*.dyc
// ---------------------------------------------------------------------------

/// Parsed `/resources/art/dynamic/spec/<body_type>.dyc`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct DynamicCharacterSpec {
    pub version: Option<u32>,
    pub skeleton: Option<String>,
    pub settings: BTreeMap<String, String>,
    pub parts_macros: BTreeMap<String, String>,
    pub masks: BTreeMap<String, Vec<(String, f32)>>,
}

impl DynamicCharacterSpec {
    /// Parse a `.dyc` file from raw bytes.
    pub fn parse(bytes: &[u8]) -> Self {
        let Ok(text) = decode_text(bytes) else {
            return Self::default();
        };
        Self::parse_str(&text)
    }

    pub fn parse_str(text: &str) -> Self {
        #[derive(Clone, Copy, PartialEq, Eq)]
        enum Section {
            Root,
            Settings,
            PartsMacros,
            Masks,
            Other,
        }

        let mut out = Self::default();
        let mut section = Section::Root;
        let mut current_mask: Option<String> = None;

        for raw_line in text.lines() {
            let line = raw_line.trim();
            if line.is_empty() || line.starts_with(';') || line.starts_with('#') {
                continue;
            }
            if line.starts_with('[') && line.ends_with(']') {
                let name = &line[1..line.len() - 1];
                section = if name.eq_ignore_ascii_case("SETTINGS") {
                    Section::Settings
                } else if name.eq_ignore_ascii_case("PARTSMACROS") {
                    Section::PartsMacros
                } else if name.eq_ignore_ascii_case("MASKS") {
                    Section::Masks
                } else {
                    Section::Other
                };
                current_mask = None;
                continue;
            }
            let Some((k, v)) = line.split_once('=') else {
                continue;
            };
            let key = k.trim();
            let val = v.trim();
            match section {
                Section::Root => {
                    if key.eq_ignore_ascii_case("Version") {
                        out.version = val.parse::<u32>().ok();
                    }
                }
                Section::Settings => {
                    if key.eq_ignore_ascii_case("Skeleton") && !val.is_empty() {
                        out.skeleton = Some(val.to_string());
                    }
                    out.settings.insert(key.to_string(), val.to_string());
                }
                Section::PartsMacros => {
                    out.parts_macros.insert(key.to_string(), val.to_string());
                }
                Section::Masks => {
                    if key.eq_ignore_ascii_case("mask") {
                        let m = val.to_string();
                        out.masks.entry(m.clone()).or_default();
                        current_mask = Some(m);
                    } else if let Some(mask_name) = &current_mask {
                        let weight = val.parse::<f32>().unwrap_or(1.0);
                        out.masks
                            .entry(mask_name.clone())
                            .or_default()
                            .push((key.to_string(), weight));
                    }
                }
                Section::Other => {}
            }
        }
        out
    }

    /// Body-type macro (`bt=bfn`, etc.) when present.
    pub fn body_type(&self) -> Option<&str> {
        self.parts_macros.get("bt").map(String::as_str)
    }

    /// Gender macro (`gen=f`, `gen=m`, etc.) when present.
    pub fn gender(&self) -> Option<&str> {
        self.parts_macros.get("gen").map(String::as_str)
    }
}

/// Convenience helper matching [`DynamicCharacterSpec::parse`].
pub fn parse_dyc_spec(bytes: &[u8]) -> DynamicCharacterSpec {
    DynamicCharacterSpec::parse(bytes)
}

// ---------------------------------------------------------------------------
// Per-slot index.xml tag extraction (for testrules.rul evaluation)
// ---------------------------------------------------------------------------

/// Tag metadata for one asset in `/resources/art/dynamic/<slot>/index.xml`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SlotAssetTags {
    pub id: u32,
    pub art_name: String,
    pub tags: Vec<String>,
    pub attachments: Vec<(u32, String)>,
}

/// Fast index of asset names, `<Tags>`, and `<Attachment>` names in a dynamic
/// slot `index.xml`, used by [`TestRules::evaluate`].
#[derive(Debug, Clone, Default)]
pub struct SlotTagIndex {
    pub by_model: HashMap<u32, SlotAssetTags>,
    pub attachment_names: HashMap<u32, String>,
}

impl SlotTagIndex {
    pub fn parse(bytes: &[u8]) -> Self {
        let Ok(text) = decode_text(bytes) else {
            return Self::default();
        };
        Self::parse_str(&text)
    }

    pub fn parse_str(text: &str) -> Self {
        let mut by_model = HashMap::new();
        let mut attachment_names = HashMap::new();

        let mut pos = 0;
        while let Some(rel_start) = text[pos..].find("<Asset>") {
            let start = pos + rel_start + "<Asset>".len();
            let Some(rel_end) = text[start..].find("</Asset>") else {
                break;
            };
            let block = &text[start..start + rel_end];
            pos = start + rel_end + "</Asset>".len();

            let Some(id) = extract_tag_text(block, "ID").and_then(|s| s.trim().parse::<u32>().ok())
            else {
                continue;
            };
            let art_name = extract_tag_text(block, "ArtName")
                .map(|s| unescape_xml(s).to_ascii_lowercase())
                .unwrap_or_default();

            let mut tags = Vec::new();
            if let Some(t_start) = block.find("<Tags>")
                && let Some(t_end) = block[t_start..].find("</Tags>")
            {
                let tags_block = &block[t_start + "<Tags>".len()..t_start + t_end];
                let mut tpos = 0;
                while let Some(rel_t) = tags_block[tpos..].find("<Tag>") {
                    let s = tpos + rel_t + "<Tag>".len();
                    let Some(e) = tags_block[s..].find("</Tag>") else {
                        break;
                    };
                    let tag = tags_block[s..s + e].trim().to_ascii_lowercase();
                    if !tag.is_empty() {
                        tags.push(tag);
                    }
                    tpos = s + e + "</Tag>".len();
                }
            }

            let mut attachments = Vec::new();
            let mut apos = 0;
            while let Some(rel_a) = block[apos..].find("<Attachment") {
                let s = apos + rel_a + "<Attachment".len();
                let Some(e) = block[s..].find('>') else {
                    break;
                };
                let attrs = &block[s..s + e];
                apos = s + e + 1;

                if let Some(att_id) =
                    extract_attr(attrs, "id").and_then(|v| v.trim().parse::<u32>().ok())
                {
                    let att_name = extract_attr(attrs, "name")
                        .or_else(|| extract_attr(attrs, "Name"))
                        .or_else(|| {
                            extract_attr(attrs, "filename").and_then(|f| {
                                let stem = f.rsplit(['/', '\\']).next().unwrap_or(f);
                                stem.split('.').next()
                            })
                        })
                        .unwrap_or("")
                        .trim()
                        .to_ascii_lowercase();
                    if !att_name.is_empty() {
                        attachment_names
                            .entry(att_id)
                            .or_insert_with(|| att_name.clone());
                        attachments.push((att_id, att_name));
                    }
                }
            }

            by_model.insert(
                id,
                SlotAssetTags {
                    id,
                    art_name,
                    tags,
                    attachments,
                },
            );
        }

        Self {
            by_model,
            attachment_names,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn testrules_parses_and_evaluates_closed_helmet_and_twilek_hood() {
        let xml = br#"<?xml version="1.0" encoding="utf-8"?>
<Rules>
  <Rule Slot="hair" Tags="helmetclosed, hoodup"/>
  <Rule Slot="facehair" Tags="helmetclosed"/>
  <Rule Slot="head" Tags="helmetclosed"/>
  <Rule Slot="chest" AttachmentName="hoodup" Tags="twilek, helmetclosed"/>
  <TagExclusion ExcludedTag="hoodup" Tags="twilek"/>
  <Group Name="helmetclosed" Tags="jkhelmet15, bhhelmet59"/>
</Rules>"#;

        let rules = parse_test_rules(xml).unwrap();
        assert_eq!(rules.rules.len(), 4);
        assert_eq!(rules.exclusions.len(), 1);
        assert_eq!(
            rules.groups.get("helmetclosed").unwrap(),
            &vec!["jkhelmet15".to_string(), "bhhelmet59".to_string()]
        );

        let mut tags = HashSet::from(["jkhelmet15".to_string()]);
        let eval = rules.evaluate(&tags, None);
        assert!(eval.is_slot_hidden("hair"));
        assert!(eval.is_slot_hidden("facehair"));
        assert!(eval.is_slot_hidden("head"));
        assert!(eval.is_attachment_hidden("chest", "hoodup"));

        // Twi'lek suppresses `hoodup`, which in turn prevents `hoodup` from hiding `hair`
        // when no helmet is worn.
        tags = HashSet::from(["twilek".to_string(), "hoodup".to_string()]);
        let eval_twi = rules.evaluate(&tags, None);
        assert!(eval_twi.excluded_tags.contains("hoodup"));
        assert!(eval_twi.is_attachment_hidden("chest", "hoodup"));
        assert!(!eval_twi.is_slot_hidden("hair"));
    }

    fn worn(files: &[(&str, &[&str])]) -> Outfit {
        Outfit {
            parts: files
                .iter()
                .map(|(mesh, extra)| crate::appearance::Part {
                    slot: file_words(mesh).first().cloned().unwrap_or_default(),
                    model: 1,
                    mesh: (*mesh).to_string(),
                    material: None,
                    overrides: vec![],
                    attachments: extra.iter().map(|a| (*a).to_string()).collect(),
                    skin_group: None,
                })
                .collect(),
            ..Default::default()
        }
    }

    #[test]
    fn a_look_loses_the_pieces_its_helmet_covers() {
        let rules = parse_test_rules(
            br#"<Rules>
  <Rule Slot="hair" Tags="helmetclosed, hoodup"/>
  <Rule Slot="facehair" Archetype="miralukan" Tags="helmetclosed"/>
  <Rule Slot="chest" AttachmentName="hoodup" Tags="helmetclosed, rakata"/>
  <TagExclusion ExcludedTag="helmetclosed" Tags="rakata"/>
  <TagExclusion ExcludedTag="hoodup" Tags="rakata"/>
  <Group Name="helmetclosed" Tags="gehelmet170"/>
</Rules>"#,
        )
        .unwrap();
        let hair = "/art/dynamic/hair/model/hair_human_non_a03_f.gr2";
        let chest = "/art/dynamic/chest/model/chest_robe01_bfn.gr2";
        let hood = "/art/dynamic/chest/model/chest_robe01_bfn_light_hoodup.gr2";
        let cape = "/art/dynamic/chest/model/chest_robe01_bfn_light_back.gr2";
        let helmet = "/art/dynamic/face/model/face_gehelmet170_bfn_archetype.gr2";
        let beard = "/art/dynamic/facehair/model/facehair_human_bfn_a01.gr2";
        let veil = "/art/dynamic/facehair/model/facehair_miralukan_bfn_a01.gr2";
        let left = |mut outfit: Outfit| {
            rules.hide_pieces(&mut outfit);
            outfit
                .parts
                .into_iter()
                .flat_map(|p| std::iter::once(p.mesh).chain(p.attachments))
                .collect::<Vec<_>>()
        };
        // The helmet takes the hair, the hood and the veil. The cape and the
        // human beard stay.
        assert_eq!(
            left(worn(&[
                (hair, &[]),
                (chest, &[hood, cape]),
                (beard, &[]),
                (veil, &[]),
                (helmet, &[]),
            ])),
            [chest, cape, beard, helmet]
        );
        // A raised hood alone takes the hair.
        assert_eq!(left(worn(&[(hair, &[]), (chest, &[hood])])), [chest, hood]);
        // Bareheaded, everything stays.
        assert_eq!(
            left(worn(&[(hair, &[]), (chest, &[cape])])),
            [hair, chest, cape]
        );
        // A species the exclusion names keeps its own pieces.
        let head = "/art/dynamic/head/model/head_rakata_bfn_a01.gr2";
        assert_eq!(
            left(worn(&[(head, &[]), (hair, &[]), (helmet, &[])])),
            [head, hair, helmet]
        );
    }

    #[test]
    fn alien_heads_only_hide_retail_rule_slots_and_closed_helmets_hide_lekku() {
        let rules = parse_test_rules(
            br#"<Rules>
  <Rule Slot="hair" Tags="helmetclosed, rubberheadshandsfeet, rubberheadshands, rubberheads"/>
  <Rule Slot="facehair" Tags="helmetclosed, rubberheadshandsfeet, rubberheadshands, rubberheads"/>
  <Rule Slot="head" Tags="helmetclosed"/>
  <Rule Slot="hand" Tags="rubberheadshandsfeet, rubberheadshands, rubberheadshandshair"/>
  <Rule Slot="face" Tags="rubberheadshandsfeet, rubberheadshands, rubberheads, rubberheadshandshair"/>
  <Rule Slot="boot" Tags="rubberheadshandsfeet"/>
  <Group Name="rubberheads" Tags="nautolan"/>
  <Group Name="rubberheadshands" Tags="duros"/>
  <Group Name="rubberheadshandshair" Tags="bothan"/>
  <Group Name="rubberheadshandsfeet" Tags="trandoshan"/>
  <Group Name="helmetclosed" Tags="gehelmet170"/>
</Rules>"#,
        )
        .unwrap();

        let chest = "/art/dynamic/chest/model/chest_robe01_bmn.gr2";
        let leg = "/art/dynamic/leg/model/leg_pants01_bmn.gr2";
        let hand = "/art/dynamic/hand/model/hand_gloves01_bmn.gr2";
        let boot = "/art/dynamic/boot/model/boot_boots01_bmn.gr2";
        let face = "/art/dynamic/face/model/face_bmn_a01.gr2";
        let hair = "/art/dynamic/hair/model/hair_human_bmn_a01.gr2";

        let left = |mut outfit: Outfit| {
            rules.hide_pieces(&mut outfit);
            outfit
                .parts
                .into_iter()
                .map(|p| p.mesh)
                .collect::<Vec<_>>()
        };

        // Duros (rubberheadshands): hides hair, facehair, hand, face; keeps head, chest, leg, boot.
        let duros_head = "/art/dynamic/head/model/head_duros_bmn_non_a01.gr2";
        assert_eq!(
            left(worn(&[
                (duros_head, &[]),
                (chest, &[]),
                (leg, &[]),
                (hand, &[]),
                (boot, &[]),
                (face, &[]),
                (hair, &[]),
            ])),
            [duros_head, chest, leg, boot]
        );

        // Nautolan (rubberheads): hides hair, facehair, face; keeps head, chest, leg, hand, boot.
        let nautolan_head = "/art/dynamic/head/model/head_nautolan_bmn_non_a01.gr2";
        assert_eq!(
            left(worn(&[
                (nautolan_head, &[]),
                (chest, &[]),
                (leg, &[]),
                (hand, &[]),
                (boot, &[]),
                (face, &[]),
                (hair, &[]),
            ])),
            [nautolan_head, chest, leg, hand, boot]
        );

        // Trandoshan (rubberheadshandsfeet): hides hair, facehair, hand, face, boot; keeps head, chest, leg.
        let trandoshan_head = "/art/dynamic/head/model/head_trandoshan_bmn_non_a01.gr2";
        assert_eq!(
            left(worn(&[
                (trandoshan_head, &[]),
                (chest, &[]),
                (leg, &[]),
                (hand, &[]),
                (boot, &[]),
                (face, &[]),
                (hair, &[]),
            ])),
            [trandoshan_head, chest, leg]
        );

        // Bothan (rubberheadshandshair): hides hand, face; keeps head, hair, chest, leg, boot.
        let bothan_head = "/art/dynamic/head/model/head_bothan_bmn_non_a01.gr2";
        assert_eq!(
            left(worn(&[
                (bothan_head, &[]),
                (chest, &[]),
                (leg, &[]),
                (hand, &[]),
                (boot, &[]),
                (face, &[]),
                (hair, &[]),
            ])),
            [bothan_head, chest, leg, boot, hair]
        );

        // Closed helmet still hides hair and head (including Twi'lek lekku).
        let twilek_head = "/art/dynamic/head/model/head_twilek_bfn_a01.gr2";
        let helmet = "/art/dynamic/face/model/face_gehelmet170_bfn_archetype.gr2";
        assert_eq!(
            left(worn(&[(twilek_head, &[]), (hair, &[]), (helmet, &[]), (chest, &[])])),
            [helmet, chest]
        );
    }

    #[test]
    fn colorscheme_index_parses_slots_and_guid() {
        let xml = br#"<?xml version="1.0" encoding="utf-8"?>
<Assets>
  <Asset>
    <ID>1717265</ID>
    <ArtName>colorscheme_jk_a09a_c01_s01</ArtName>
    <CustomData>
      <ColorScheme>
        <Name>colorscheme_jk_a09a_c01_s01</Name>
        <Guid>1717265</Guid>
        <slot name="boot" primary="1000673" secondary="1717295" />
        <slot name="chest" primary="1000673" secondary="1717295" />
        <slot name="face" primary="1702688" secondary="1002212" />
      </ColorScheme>
    </CustomData>
  </Asset>
</Assets>"#;

        let index = parse_color_scheme_index(xml);
        let scheme = index.get(1717265).unwrap();
        assert_eq!(scheme.guid, 1717265);
        assert_eq!(scheme.art_name, "colorscheme_jk_a09a_c01_s01");
        assert_eq!(scheme.slot("chest").unwrap().primary, Some(1000673));
        assert_eq!(scheme.slot("chest").unwrap().secondary, Some(1717295));
        assert_eq!(scheme.slot("face").unwrap().primary, Some(1702688));
        assert!(index.get_by_name("colorscheme_jk_a09a_c01_s01").is_some());
    }

    #[test]
    fn dyc_parses_skeleton_macros_and_masks() {
        let dyc = b"Version=2
[SETTINGS]
  Skeleton=bfnnew_skeleton.gr2
[PARTSMACROS]
  bt=bfn
  gen=f
[MASKS]
  mask=upperbody
    LowerBack=1
    Chest=1
  mask=face
    Head=1
";
        let spec = parse_dyc_spec(dyc);
        assert_eq!(spec.version, Some(2));
        assert_eq!(spec.skeleton.as_deref(), Some("bfnnew_skeleton.gr2"));
        assert_eq!(spec.body_type(), Some("bfn"));
        assert_eq!(spec.gender(), Some("f"));
        assert_eq!(spec.masks["upperbody"].len(), 2);
        assert_eq!(spec.masks["face"], vec![("Head".to_string(), 1.0)]);
    }

    #[test]
    fn slot_tag_index_splits_windows_and_posix_attachment_paths() {
        let xml = r#"<Assets>
          <Asset>
            <ID>42</ID>
            <ArtName>chest_test</ArtName>
            <Attachments>
              <Attachment id="10" filename="attachments\hoodup.gr2" />
              <Attachment id="11" filename="attachments/cape.gr2" />
            </Attachments>
          </Asset>
        </Assets>"#;
        let idx = SlotTagIndex::parse_str(xml);
        assert_eq!(
            idx.attachment_names.get(&10).map(String::as_str),
            Some("hoodup")
        );
        assert_eq!(
            idx.attachment_names.get(&11).map(String::as_str),
            Some("cape")
        );
    }
}
