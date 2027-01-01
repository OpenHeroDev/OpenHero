//! GUI profile discovery, XML parsing, and version migration.

/// One value of a GUI profile, typed the way the profile file types it.
#[derive(Debug, Clone, PartialEq)]
pub enum OptionValue {
    Bool(bool),
    Number(f64),
    Text(String),
}

/// One saved window setting: the window's bucket, the option and its value.
#[derive(Debug, Clone, PartialEq)]
pub struct ProfileOption {
    pub bucket: String,
    pub option: String,
    pub value: OptionValue,
}

/// One saved SWTOR GUI profile XML found in the user's SWTOR settings folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavedProfile {
    pub name: String,
    pub path: std::path::PathBuf,
}

/// Locate SWTOR's `settings` directory (containing `GUIProfiles/` and
/// `client_settings.ini`) on this machine.
pub fn find_swtor_settings_dir(install_root: &std::path::Path) -> Option<std::path::PathBuf> {
    let mut candidates = Vec::new();
    if let Some(steamapps) = install_root.parent().and_then(|p| p.parent()) {
        candidates.push(steamapps.join(
            "compatdata/1286830/pfx/drive_c/users/steamuser/AppData/Local/SWTOR/swtor/settings",
        ));
    }
    if let Ok(home) = std::env::var("HOME") {
        let h = std::path::PathBuf::from(home);
        candidates.push(h.join(
            ".local/share/Steam/steamapps/compatdata/1286830/pfx/drive_c/users/steamuser/AppData/Local/SWTOR/swtor/settings",
        ));
        candidates.push(h.join(
            ".steam/steam/steamapps/compatdata/1286830/pfx/drive_c/users/steamuser/AppData/Local/SWTOR/swtor/settings",
        ));
    }
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        candidates.push(std::path::PathBuf::from(local).join("SWTOR/swtor/settings"));
    }
    candidates
        .into_iter()
        .find(|p| p.join("GUIProfiles").is_dir())
}

/// Finds SWTOR's `GUIProfiles` XMLs and the active `GUI_Current_Profile` from
/// `he3000_*_PlayerGUIState.ini` on this machine.
pub fn discover_profiles(install_root: &std::path::Path) -> (Vec<SavedProfile>, Option<String>) {
    let Some(settings) = find_swtor_settings_dir(install_root) else {
        return (Vec::new(), None);
    };

    let mut profiles = Vec::new();
    if let Ok(entries) = std::fs::read_dir(settings.join("GUIProfiles")) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) == Some("xml")
                && let Some(stem) = path.file_stem().and_then(|s| s.to_str())
            {
                profiles.push(SavedProfile {
                    name: stem.to_string(),
                    path,
                });
            }
        }
    }
    profiles.sort_by(|a, b| a.name.cmp(&b.name));

    let mut current: Option<(std::time::SystemTime, String)> = None;
    if let Ok(entries) = std::fs::read_dir(&settings) {
        for entry in entries.flatten() {
            let path = entry.path();
            let Some(fname) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if !fname.ends_with("_PlayerGUIState.ini") {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(&path) else {
                continue;
            };
            let Some(val) = text.lines().find_map(|line| {
                let (k, v) = line.split_once('=')?;
                (k.trim() == "GUI_Current_Profile").then(|| v.trim().to_string())
            }) else {
                continue;
            };
            let mtime = entry
                .metadata()
                .and_then(|m| m.modified())
                .unwrap_or(std::time::UNIX_EPOCH);
            if current.as_ref().is_none_or(|(t, _)| mtime > *t) {
                current = Some((mtime, val));
            }
        }
    }

    (profiles, current.map(|(_, name)| name))
}

/// Read a profile file. It is two levels deep: a bucket element per window,
/// holding one element per option with `Type` (2 a switch, 3 a number) and
/// `Value` attributes.
pub fn parse_profile(xml: &str) -> Vec<ProfileOption> {
    let mut out = Vec::new();
    let mut bucket: Option<String> = None;
    let mut depth = 0usize;
    let mut rest = xml;
    while let Some(open) = rest.find('<') {
        rest = &rest[open + 1..];
        let Some(close) = rest.find('>') else { break };
        let element = &rest[..close];
        rest = &rest[close + 1..];
        if element.starts_with('?') || element.starts_with('!') {
            continue;
        }
        if let Some(_end) = element.strip_prefix('/') {
            depth = depth.saturating_sub(1);
            if depth == 1 {
                bucket = None;
            }
            continue;
        }
        let self_closing = element.ends_with('/');
        let element = element.trim_end_matches('/').trim();
        let tag = element.split_whitespace().next().unwrap_or("");
        if depth == 1 && !self_closing {
            bucket = Some(tag.to_string());
        }
        if depth == 2
            && let Some(bucket) = &bucket
        {
            let attribute = |name: &str| {
                let key = format!("{name}=\"");
                let at = element.find(&key)? + key.len();
                let end = element[at..].find('"')?;
                Some(element[at..at + end].to_string())
            };
            if let (Some(kind), Some(value)) = (attribute("Type"), attribute("Value")) {
                let value = match kind.as_str() {
                    "1" | "3" => OptionValue::Number(value.parse().unwrap_or(0.0)),
                    "2" => OptionValue::Bool(
                        value != "0" && !value.eq_ignore_ascii_case("false") && !value.is_empty(),
                    ),
                    _ => OptionValue::Text(without_entities(&value)),
                };
                out.push(ProfileOption {
                    bucket: bucket.clone(),
                    option: tag.to_string(),
                    value,
                });
            }
        }
        if !self_closing {
            depth += 1;
        }
    }
    out
}

/// The text of an attribute with the characters that XML writes out.
fn without_entities(text: &str) -> String {
    text.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

/// Kind of change inside a `<GUIProfileVersion>` block.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MigrationKind {
    Add,
    Modify,
}

/// One option-level migration entry from `/gfx/profiles/gui_profile_versions.xml`.
#[derive(Debug, Clone, PartialEq)]
pub struct ProfileMigrationOp {
    pub kind: MigrationKind,
    pub option: ProfileOption,
    pub required_change_value: Option<String>,
}

/// All migration entries for one `<GUIProfileVersion Version="N">`.
#[derive(Debug, Clone, PartialEq)]
pub struct ProfileVersionMigration {
    pub version: u32,
    pub ops: Vec<ProfileMigrationOp>,
}

fn xml_attr(element: &str, name: &str) -> Option<String> {
    let key = format!("{name}=\"");
    let at = element.find(&key)? + key.len();
    let end = element[at..].find('"')?;
    Some(element[at..at + end].to_string())
}

/// Parse the `Version` attribute from `<GUIProfile Version="N">`, defaulting to `1`.
pub fn parse_profile_version_number(xml: &str) -> u32 {
    let mut rest = xml;
    while let Some(open) = rest.find('<') {
        rest = &rest[open + 1..];
        let Some(close) = rest.find('>') else { break };
        let element = rest[..close].trim();
        rest = &rest[close + 1..];
        if element.starts_with("GUIProfile")
            && !element.starts_with("GUIProfileVersions")
            && !element.starts_with("GUIProfiles")
        {
            return xml_attr(element, "Version")
                .and_then(|v| v.trim().parse::<u32>().ok())
                .unwrap_or(1);
        }
    }
    1
}

/// Parse `/gfx/profiles/gui_profile_versions.xml` into versioned migration steps
/// sorted ascending by version number.
pub fn parse_profile_versions_xml(xml: &str) -> Vec<ProfileVersionMigration> {
    let mut out: Vec<ProfileVersionMigration> = Vec::new();
    let mut current_version: Option<u32> = None;
    let mut current_ops: Vec<ProfileMigrationOp> = Vec::new();
    let mut current_kind: Option<MigrationKind> = None;
    let mut current_bucket: Option<String> = None;
    let mut depth = 0usize;
    let mut rest = xml;

    while let Some(open) = rest.find('<') {
        rest = &rest[open + 1..];
        let Some(close) = rest.find('>') else { break };
        let raw = &rest[..close];
        rest = &rest[close + 1..];
        if raw.starts_with('?') || raw.starts_with('!') {
            continue;
        }
        if raw.starts_with('/') {
            depth = depth.saturating_sub(1);
            match depth {
                1 => {
                    if let Some(ver) = current_version.take() {
                        out.push(ProfileVersionMigration {
                            version: ver,
                            ops: std::mem::take(&mut current_ops),
                        });
                    }
                    current_kind = None;
                    current_bucket = None;
                }
                2 => {
                    current_kind = None;
                    current_bucket = None;
                }
                3 => {
                    current_bucket = None;
                }
                _ => {}
            }
            continue;
        }
        let self_closing = raw.trim_end().ends_with('/');
        let element = raw.trim_end_matches('/').trim();
        let tag = element.split_whitespace().next().unwrap_or("");
        match depth {
            1 if !self_closing && (tag == "GUIProfileVersion" || tag == "Version") => {
                current_version =
                    xml_attr(element, "Version").and_then(|v| v.trim().parse::<u32>().ok());
                current_ops.clear();
            }
            2 if !self_closing && current_version.is_some() => {
                let kind = xml_attr(element, "Type");
                current_kind = match (tag, kind.as_deref()) {
                    ("Add", _) | (_, Some("1")) => Some(MigrationKind::Add),
                    ("Modify", _) | (_, Some("2")) => Some(MigrationKind::Modify),
                    _ => None,
                };
            }
            3 if !self_closing && current_kind.is_some() => {
                current_bucket = Some(tag.to_string());
            }
            4 if current_kind.is_some() => {
                if let (Some(kind), Some(bucket), Some(ty), Some(value)) = (
                    current_kind,
                    current_bucket.as_ref(),
                    xml_attr(element, "Type"),
                    xml_attr(element, "Value"),
                ) {
                    let parsed_val = match ty.as_str() {
                        "1" | "3" => OptionValue::Number(value.parse().unwrap_or(0.0)),
                        "2" => OptionValue::Bool(
                            value != "0"
                                && !value.eq_ignore_ascii_case("false")
                                && !value.is_empty(),
                        ),
                        _ => OptionValue::Text(value),
                    };
                    current_ops.push(ProfileMigrationOp {
                        kind,
                        option: ProfileOption {
                            bucket: bucket.clone(),
                            option: tag.to_string(),
                            value: parsed_val,
                        },
                        required_change_value: xml_attr(element, "RequiredChangeValue"),
                    });
                }
            }
            _ => {}
        }
        if !self_closing {
            depth += 1;
        }
    }
    out.sort_by_key(|m| m.version);
    out
}

fn option_matches_required(value: &OptionValue, required: &str) -> bool {
    match value {
        OptionValue::Bool(b) => {
            let req_bool =
                required != "0" && !required.eq_ignore_ascii_case("false") && !required.is_empty();
            *b == req_bool
        }
        OptionValue::Number(n) => required
            .trim()
            .parse::<f64>()
            .is_ok_and(|r| (*n - r).abs() < 1e-4),
        OptionValue::Text(t) => t.eq_ignore_ascii_case(required.trim()),
    }
}

/// Apply all profile migrations with `migration.version > profile_version`
/// in ascending order, returning the resulting profile version.
pub fn migrate_profile_options(
    profile_version: u32,
    options: &mut Vec<ProfileOption>,
    migrations: &[ProfileVersionMigration],
) -> u32 {
    let mut version = profile_version;
    for migration in migrations {
        if migration.version <= profile_version {
            continue;
        }
        for op in &migration.ops {
            let existing = options.iter_mut().find(|o| {
                o.bucket.eq_ignore_ascii_case(&op.option.bucket)
                    && o.option.eq_ignore_ascii_case(&op.option.option)
            });
            match op.kind {
                MigrationKind::Add => {
                    if existing.is_none() {
                        options.push(op.option.clone());
                    }
                }
                MigrationKind::Modify => match existing {
                    Some(slot) => {
                        let allowed = op
                            .required_change_value
                            .as_deref()
                            .is_none_or(|req| option_matches_required(&slot.value, req));
                        if allowed {
                            slot.value = op.option.value.clone();
                        }
                    }
                    None => {
                        if op.required_change_value.is_none() {
                            options.push(op.option.clone());
                        }
                    }
                },
            }
        }
        version = version.max(migration.version);
    }
    version
}

/// Parse `/gfx/profiles/defaultProfiles.xml` `<Profile Filename="..." DisplayName="..."/>`
/// entries into `(display_name, file_stem)` pairs.
pub fn parse_default_profiles_xml(xml: &str) -> Vec<(String, String)> {
    fn attr<'a>(tag: &'a str, key: &str) -> Option<&'a str> {
        let needle = format!("{key}=\"");
        let start = tag.find(&needle)? + needle.len();
        let end = tag[start..].find('"')? + start;
        Some(&tag[start..end])
    }
    let mut out = Vec::new();
    let mut rest = xml;
    while let Some(pos) = rest.find("<Profile") {
        rest = &rest[pos + "<Profile".len()..];
        let Some(end) = rest.find('>') else {
            break;
        };
        let tag = &rest[..end];
        rest = &rest[end + 1..];
        let Some(filename) = attr(tag, "Filename") else {
            continue;
        };
        let stem = filename
            .trim()
            .strip_suffix(".xml")
            .or_else(|| filename.trim().strip_suffix(".XML"))
            .unwrap_or(filename.trim());
        if stem.is_empty() {
            continue;
        }
        let display = attr(tag, "DisplayName")
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(stem);
        out.push((display.to_string(), stem.to_string()));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_profile_gives_each_window_option_with_its_type() {
        let xml = r#"<GUIProfile Version="5">
	<PlayerPortrait>
		<anchorXOffset Type="3" Value="-245.000000" />
		<enabled Type="2" Value="1" />
	</PlayerPortrait>
	<MiniMap>
		<enabled Type="2" Value="0" />
	</MiniMap>
</GUIProfile>"#;
        let options = parse_profile(xml);
        assert_eq!(
            options,
            vec![
                ProfileOption {
                    bucket: "PlayerPortrait".into(),
                    option: "anchorXOffset".into(),
                    value: OptionValue::Number(-245.0),
                },
                ProfileOption {
                    bucket: "PlayerPortrait".into(),
                    option: "enabled".into(),
                    value: OptionValue::Bool(true),
                },
                ProfileOption {
                    bucket: "MiniMap".into(),
                    option: "enabled".into(),
                    value: OptionValue::Bool(false),
                },
            ]
        );
    }

    #[test]
    fn migrates_older_profile_versions_without_clobbering_existing_adds() {
        let versions_xml = r#"
<GUIProfileVersions>
  <GUIProfileVersion Version="2">
    <Add Type="1">
      <MiniMap>
        <mapzoom Type="3" Value="1.0" />
        <newFlag Type="2" Value="1" />
      </MiniMap>
    </Add>
    <Modify Type="2">
      <Global>
        <EnableMovableWindows Type="2" Value="1" />
      </Global>
      <MissionTracker>
        <FontSize Type="3" Value="16.0" RequiredChangeValue="12.0" />
      </MissionTracker>
    </Modify>
  </GUIProfileVersion>
</GUIProfileVersions>"#;
        let profile_xml = r#"<GUIProfile Version="1">
  <MiniMap>
    <mapzoom Type="3" Value="2.5" />
  </MiniMap>
  <Global>
    <EnableMovableWindows Type="2" Value="0" />
  </Global>
  <MissionTracker>
    <FontSize Type="3" Value="18.0" />
  </MissionTracker>
</GUIProfile>"#;
        assert_eq!(parse_profile_version_number(profile_xml), 1);
        let migrations = parse_profile_versions_xml(versions_xml);
        let mut opts = parse_profile(profile_xml);
        let new_ver = migrate_profile_options(1, &mut opts, &migrations);
        assert_eq!(new_ver, 2);
        // Existing `mapzoom` is preserved by `<Add>`, while missing `newFlag` is added.
        assert!(opts.contains(&ProfileOption {
            bucket: "MiniMap".into(),
            option: "mapzoom".into(),
            value: OptionValue::Number(2.5),
        }));
        assert!(opts.contains(&ProfileOption {
            bucket: "MiniMap".into(),
            option: "newFlag".into(),
            value: OptionValue::Bool(true),
        }));
        // Unconditional `<Modify>` updates `EnableMovableWindows`.
        assert!(opts.contains(&ProfileOption {
            bucket: "Global".into(),
            option: "EnableMovableWindows".into(),
            value: OptionValue::Bool(true),
        }));
        // `RequiredChangeValue="12.0"` did not match `18.0`, so `FontSize` stays `18.0`.
        assert!(opts.contains(&ProfileOption {
            bucket: "MissionTracker".into(),
            option: "FontSize".into(),
            value: OptionValue::Number(18.0),
        }));
    }
}
