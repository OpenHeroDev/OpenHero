//! Exhaustive census of all SWTOR combat visual effects, particle, epp,
//! GOM schema, and animation/appearance data across the entire install.
//!
//! Usage:
//!   OPENHERO_GAME_DIR=<install> cargo run --release -p cli --example vfx_census -- <out_dir>

use std::collections::{BTreeMap, HashMap};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use fmt_swtor::gom::fields::{Field, Value};
use fmt_swtor::gom::{bucket, epp, pack, prototype, schema};
use tor_vfs::Install;

fn decode_text(bytes: &[u8]) -> Option<String> {
    if bytes.starts_with(&[0xff, 0xfe])
        || (bytes.len() >= 2 && bytes.len().is_multiple_of(2) && bytes[1] == 0)
    {
        let body = bytes.strip_prefix(&[0xff, 0xfe]).unwrap_or(bytes);
        let units: Vec<u16> = body
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        String::from_utf16(&units).ok()
    } else {
        let utf8 = bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(bytes);
        std::str::from_utf8(utf8).ok().map(str::to_string)
    }
}

fn short_val(v: &Value) -> String {
    match v {
        Value::Str(s) => {
            let cut = s.floor_char_boundary(48);
            if cut < s.len() {
                format!("{:?}...", &s[..cut])
            } else {
                format!("{s:?}")
            }
        }
        Value::List(items) => {
            if items.len() <= 4 {
                let inner: Vec<String> = items.iter().map(short_val).collect();
                format!("[{}]", inner.join(", "))
            } else {
                format!("list[{}]", items.len())
            }
        }
        Value::Map(entries) => format!("map[{}]", entries.len()),
        Value::Object(fields) => format!("obj[{}]", fields.len()),
        Value::Ref(x) => format!("ref:{x:016x}"),
        Value::Ref2(x) => format!("ref2:{x:016x}"),
        Value::Int(x) => x.to_string(),
        Value::Enum(x) => format!("enum:{x}"),
        Value::Time(x) => format!("time:{x}"),
        Value::Bool(b) => b.to_string(),
        Value::Float(f) => format!("{f:.4}"),
        Value::Vec3(v) => format!("({:.3},{:.3},{:.3})", v[0], v[1], v[2]),
    }
}

fn key_num(v: &Value) -> Option<i64> {
    match v {
        Value::Int(k) | Value::Enum(k) => Some(*k),
        _ => None,
    }
}

#[derive(Default)]
struct DistinctTracker {
    count: usize,
    values: BTreeMap<String, usize>,
    capped: bool,
}

impl DistinctTracker {
    fn add(&mut self, val: &str) {
        self.count += 1;
        let trimmed = val.trim();
        let s = if trimmed.len() > 80 {
            let cut = trimmed.floor_char_boundary(80);
            format!("{}...", &trimmed[..cut])
        } else {
            trimmed.to_string()
        };
        if let Some(c) = self.values.get_mut(&s) {
            *c += 1;
        } else if self.values.len() < 60 {
            self.values.insert(s, 1);
        } else {
            self.capped = true;
        }
    }

    fn format_samples(&self, max_show: usize) -> String {
        let mut pairs: Vec<(&String, &usize)> = self.values.iter().collect();
        pairs.sort_by(|a, b| b.1.cmp(a.1).then_with(|| a.0.cmp(b.0)));
        let shown: Vec<String> = pairs
            .into_iter()
            .take(max_show)
            .map(|(k, c)| format!("{k:?}({c})"))
            .collect();
        let suffix = if self.capped || self.values.len() > max_show {
            format!(
                " ... (+{} more)",
                self.values.len().saturating_sub(max_show)
            )
        } else {
            String::new()
        };
        format!("{}{}", shown.join(", "), suffix)
    }
}

fn load_emu_names() -> HashMap<u64, String> {
    let mut out = HashMap::new();
    let path = Path::new("/run/media/system/HD2/working files/scratch/emu/GomFields.kt");
    let Ok(text) = std::fs::read_to_string(path) else {
        return out;
    };
    for line in text.lines() {
        let l = line.trim();
        if let Some(rest) = l.strip_prefix("const val ")
            && let Some((name, val_part)) = rest.split_once('=')
        {
            let name = name.trim().trim_end_matches(": Long").trim();
            let num_str = val_part
                .trim()
                .trim_end_matches('L')
                .trim_end_matches(';')
                .trim();
            let parsed = if let Some(hex) = num_str.strip_prefix("0x") {
                u64::from_str_radix(hex, 16).ok()
            } else {
                num_str.parse::<u64>().ok()
            };
            if let Some(id) = parsed {
                out.insert(id, name.to_string());
            }
        }
    }
    out
}

fn run_schema_census(install: &Install, id_to_name: &HashMap<u64, String>, out_dir: &Path) {
    let mut out = String::new();
    let Some(Ok(bytes)) = install.read("/resources/systemgenerated/client.gom") else {
        let _ = writeln!(
            out,
            "ERROR: could not read /resources/systemgenerated/client.gom"
        );
        let _ = std::fs::write(out_dir.join("gom_schema_vfx.txt"), out);
        return;
    };
    let recs = schema::read(&bytes).expect("parse client.gom");

    let keywords = [
        "epp",
        "fx",
        "appear",
        "action",
        "command",
        "trigger",
        "proj",
        "particle",
        "anim",
        "play",
        "caster",
        "target",
        "bone",
        "camera",
        "shake",
        "sound",
        "audio",
        "weapon",
        "saber",
        "overlay",
        "channel",
        "abort",
        "beam",
        "lightning",
        "decal",
    ];
    let matches_kw = |vals: &[&str]| {
        vals.iter().any(|v| {
            let low = v.to_ascii_lowercase();
            keywords.iter().any(|kw| low.contains(kw))
        })
    };

    let _ = writeln!(out, "=== CLIENT.GOM ENUMS MATCHING VFX/EPP/ANIM/COMBAT ===");
    for r in &recs {
        if schema::kind(r) != schema::Kind::Enum {
            continue;
        }
        let Ok(vals) = schema::enum_values(r) else {
            continue;
        };
        let rname = id_to_name.get(&r.id).map(String::as_str).unwrap_or("");
        let name_match = {
            let low = rname.to_ascii_lowercase();
            keywords.iter().any(|kw| low.contains(kw))
        };
        if name_match || matches_kw(&vals) {
            let _ = writeln!(
                out,
                "\nENUM 0x{:016x} {} [{} values]:",
                r.id,
                if rname.is_empty() { "<unnamed>" } else { rname },
                vals.len()
            );
            for (i, v) in vals.iter().enumerate() {
                let _ = writeln!(out, "  {:3} (1-based {:3}): {}", i, i + 1, v);
            }
        }
    }

    let _ = std::fs::write(out_dir.join("gom_schema_vfx.txt"), out);
}

#[derive(Default)]
struct CmdKindStats {
    count: usize,
    map_keys: BTreeMap<(u64, i64), DistinctTracker>,
    other_fields: BTreeMap<u64, DistinctTracker>,
    example_epp: String,
}

fn run_epp_census(install: &Install, id_to_name: &HashMap<u64, String>, out_dir: &Path) {
    let mut out = String::new();
    let mut epp_count = 0usize;
    let mut top_fields: BTreeMap<u64, DistinctTracker> = BTreeMap::new();
    let mut step_fields: BTreeMap<u64, DistinctTracker> = BTreeMap::new();
    let mut triggers_seen: BTreeMap<i64, usize> = BTreeMap::new();
    let mut triggers_rep_seen: BTreeMap<i64, usize> = BTreeMap::new();
    let mut cmd_kinds: BTreeMap<i64, CmdKindStats> = BTreeMap::new();
    let mut dyn_bind_names: DistinctTracker = DistinctTracker::default();
    let mut fx_param_names: DistinctTracker = DistinctTracker::default();

    let mut visit_epp = |name: &str, fields: &[Field]| {
        if !name.starts_with("epp.") {
            return;
        }
        epp_count += 1;
        for f in fields {
            top_fields
                .entry(f.id)
                .or_default()
                .add(&short_val(&f.value));
            if f.id == epp::TRIGGERS
                && let Value::Map(entries) = &f.value
            {
                for (k, _) in entries {
                    if let Some(id) = key_num(k) {
                        *triggers_seen.entry(id).or_default() += 1;
                    }
                }
            }
            if f.id == epp::REPEATABLE_STEPS
                && let Value::Map(entries) = &f.value
            {
                for (k, _) in entries {
                    if let Some(id) = key_num(k) {
                        *triggers_rep_seen.entry(id).or_default() += 1;
                    }
                }
            }
            if f.id == epp::STEPS
                && let Value::List(steps) = &f.value
            {
                for step in steps {
                    let Value::Object(sfields) = step else {
                        continue;
                    };
                    for sf in sfields {
                        step_fields
                            .entry(sf.id)
                            .or_default()
                            .add(&short_val(&sf.value));
                        if sf.id == epp::COMMANDS
                            && let Value::List(cmds) = &sf.value
                        {
                            for cmd in cmds {
                                let Value::Object(cfields) = cmd else {
                                    continue;
                                };
                                let kind = cfields
                                    .iter()
                                    .find(|cf| cf.id == epp::COMMAND_KIND)
                                    .and_then(|cf| key_num(&cf.value))
                                    .unwrap_or(-1);
                                let stats = cmd_kinds.entry(kind).or_default();
                                stats.count += 1;
                                if stats.example_epp.is_empty() {
                                    stats.example_epp = name.to_string();
                                }
                                for cf in cfields {
                                    if let Value::Map(entries) = &cf.value {
                                        for (mk, mv) in entries {
                                            if let Some(knum) = key_num(mk) {
                                                stats
                                                    .map_keys
                                                    .entry((cf.id, knum))
                                                    .or_default()
                                                    .add(&short_val(mv));
                                                if knum == epp::KEY_FX_PARAMS
                                                    && let Value::List(items) = mv
                                                {
                                                    for pair in items.chunks(2) {
                                                        if let Some(Value::Str(p)) = pair.first() {
                                                            fx_param_names.add(p);
                                                        }
                                                    }
                                                }
                                                if knum == epp::KEY_FX_DYN_BIND
                                                    && let Value::List(items) = mv
                                                {
                                                    for item in items {
                                                        if let Value::Str(p) = item {
                                                            dyn_bind_names.add(p);
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    } else {
                                        stats
                                            .other_fields
                                            .entry(cf.id)
                                            .or_default()
                                            .add(&short_val(&cf.value));
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    };

    let (mut pinf, mut pbck) = (None, None);
    for (h, l) in install.iter() {
        let archive = install
            .archive_path(l.archive)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default();
        if !archive.starts_with("swtor_main_global") {
            continue;
        }
        match install.read_hash_prefix(*h, 4) {
            Some(Ok(p)) if p.starts_with(b"PINF") => pinf = Some(*h),
            Some(Ok(p)) if p.starts_with(b"PBCK") => pbck = Some(*h),
            _ => {}
        }
    }
    let objects = pack::objects(&install.read_hash(pinf.expect("PINF")).unwrap().unwrap()).unwrap();
    let buckets = pack::buckets(&install.read_hash(pbck.expect("PBCK")).unwrap().unwrap()).unwrap();

    for name in &buckets {
        if let Some(Ok(bytes)) = install.read(&pack::bucket_path(name)) {
            for node in bucket::read(&bytes).unwrap_or_default() {
                if node.name.starts_with("epp.")
                    && let Ok(decoded) = node.decode()
                {
                    visit_epp(node.name, &decoded.fields);
                }
            }
        }
    }
    for o in objects.iter().filter(|o| o.is_prototype()) {
        if let Some(Ok(bytes)) = install.read(&pack::prototype_path(o.id))
            && let Ok(node) = prototype::read(&bytes)
            && node.name.starts_with("epp.")
            && let Ok(decoded) = node.decode()
        {
            visit_epp(node.name, &decoded.fields);
        }
    }

    let fname = |id: u64| -> String {
        id_to_name
            .get(&id)
            .cloned()
            .unwrap_or_else(|| format!("0x{id:016x}"))
    };

    let _ = writeln!(
        out,
        "EPP CENSUS: {epp_count} epp.* objects (scanned {} buckets)",
        buckets.len()
    );

    let _ = writeln!(out, "\n=== EPP TOP-LEVEL FIELDS ===");
    for (id, tr) in &top_fields {
        let _ = writeln!(
            out,
            "  0x{:016x} {:42} count={:6} samples: {}",
            id,
            fname(*id),
            tr.count,
            tr.format_samples(5)
        );
    }

    let _ = writeln!(out, "\n=== EPP STEP-LEVEL FIELDS ===");
    for (id, tr) in &step_fields {
        let _ = writeln!(
            out,
            "  0x{:016x} {:42} count={:6} samples: {}",
            id,
            fname(*id),
            tr.count,
            tr.format_samples(5)
        );
    }

    let _ = writeln!(out, "\n=== EPP TRIGGERS (one-shot) ===");
    for (id, c) in &triggers_seen {
        let _ = writeln!(out, "  trigger {:4}: {c}", id);
    }

    let _ = writeln!(out, "\n=== EPP TRIGGERS (repeatable) ===");
    for (id, c) in &triggers_rep_seen {
        let _ = writeln!(out, "  trigger {:4}: {c}", id);
    }

    let _ = writeln!(out, "\n=== EPP COMMAND KINDS & ALL KEYS ===");
    for (kind, st) in &cmd_kinds {
        let _ = writeln!(
            out,
            "\nCOMMAND_KIND {} (count={}, example={}):",
            kind, st.count, st.example_epp
        );
        for (fid, tr) in &st.other_fields {
            if *fid == epp::COMMAND_KIND {
                continue;
            }
            let _ = writeln!(
                out,
                "  field 0x{:016x} ({}) count={}: {}",
                fid,
                fname(*fid),
                tr.count,
                tr.format_samples(6)
            );
        }
        for ((fid, knum), tr) in &st.map_keys {
            let _ = writeln!(
                out,
                "  map 0x{:016x} ({}) [key {:3}] count={:6}: {}",
                fid,
                fname(*fid),
                knum,
                tr.count,
                tr.format_samples(6)
            );
        }
    }

    let _ = writeln!(out, "\n=== ALL @PARAM NAMES IN KEY_FX_PARAMS (31) ===");
    for (k, c) in &fx_param_names.values {
        let _ = writeln!(out, "  {:40} {c}", k);
    }
    if fx_param_names.capped {
        let _ = writeln!(out, "  (capped at 60)");
    }

    let _ = writeln!(out, "\n=== ALL DYN BIND NAMES IN KEY_FX_DYN_BIND (64) ===");
    for (k, c) in &dyn_bind_names.values {
        let _ = writeln!(out, "  {:40} {c}", k);
    }

    let _ = std::fs::write(out_dir.join("epp_census.txt"), out);
}

fn run_fxspec_prt_census(game_dir: &Path, out_dir: &Path) {
    let mut out = String::new();
    let assets_dir = game_dir.join("Assets");

    let mut fxspec_count = 0usize;
    let mut prt_count = 0usize;
    let mut appearance_count = 0usize;
    let mut aam_count = 0usize;

    let mut fx_classes: BTreeMap<String, usize> = BTreeMap::new();
    let mut fx_top_scalars: BTreeMap<String, DistinctTracker> = BTreeMap::new();
    let mut fx_list_counts: BTreeMap<String, usize> = BTreeMap::new();
    let mut fx_list_fields: BTreeMap<String, BTreeMap<String, DistinctTracker>> = BTreeMap::new();
    let mut fx_at_params: BTreeMap<String, usize> = BTreeMap::new();

    let mut prt_sections: BTreeMap<String, usize> = BTreeMap::new();
    let mut prt_props: BTreeMap<String, DistinctTracker> = BTreeMap::new();

    let mut app_sub_tags: BTreeMap<String, DistinctTracker> = BTreeMap::new();
    let mut app_act_tags: BTreeMap<String, DistinctTracker> = BTreeMap::new();
    let mut aam_tags: BTreeMap<String, DistinctTracker> = BTreeMap::new();

    let mut tor_files: Vec<PathBuf> = Vec::new();
    if let Ok(rd) = std::fs::read_dir(&assets_dir) {
        for ent in rd.flatten() {
            let p = ent.path();
            if p.extension().and_then(|s| s.to_str()) == Some("tor") {
                let name = p.file_name().and_then(|s| s.to_str()).unwrap_or("");
                if name.contains("art_fx") || name.contains("anim") || name.contains("gamedata") {
                    tor_files.push(p);
                }
            }
        }
    }
    tor_files.sort();

    for tor_path in &tor_files {
        let Ok(data) = std::fs::read(tor_path) else {
            continue;
        };
        let Ok(entries) = tor_vfs::myp::entries(&data) else {
            continue;
        };
        for entry in &entries {
            let Ok(raw) = tor_vfs::myp::read(&data, entry) else {
                continue;
            };
            if raw.len() < 8
                || &raw[..4] == b"DDS "
                || &raw[..4] == b"GAWB"
                || &raw[..4] == b"JAWB"
                || &raw[..4] == b"BKHD"
            {
                continue;
            }
            let Some(text) = decode_text(&raw) else {
                continue;
            };
            let trimmed = text.trim_start_matches('\u{feff}').trim_start();
            if trimmed.starts_with("<nodeWClasses>") && trimmed.contains("_FxSpec") {
                fxspec_count += 1;
                if let Ok(root) = fmt_swtor::mat::read_xml(trimmed) {
                    for ch in &root.children {
                        if ch.name.eq_ignore_ascii_case("classList")
                            || ch.name.eq_ignore_ascii_case("classes")
                        {
                            for c in &ch.children {
                                let t = c.text.trim();
                                if !t.is_empty() {
                                    *fx_classes.entry(t.to_string()).or_default() += 1;
                                }
                            }
                        }
                    }
                    if let Some(node) = root.child("marshalData").and_then(|m| m.child("node")) {
                        for field in &node.children {
                            let Some(fname) = field.attribute("name") else {
                                continue;
                            };
                            if field.children.is_empty() {
                                fx_top_scalars
                                    .entry(fname.to_string())
                                    .or_default()
                                    .add(&field.text);
                            } else if fname == "_fxMasterGroup" {
                                *fx_list_counts.entry(fname.to_string()).or_default() += 1;
                                let map = fx_list_fields.entry(fname.to_string()).or_default();
                                for c in &field.children {
                                    if let Some(k) = c.attribute("name") {
                                        let v = c.text.trim();
                                        if v.starts_with('@') {
                                            *fx_at_params.entry(v.to_string()).or_default() += 1;
                                        }
                                        map.entry(k.to_string()).or_default().add(v);
                                    }
                                }
                            } else {
                                *fx_list_counts.entry(fname.to_string()).or_default() +=
                                    field.children.len();
                                let map = fx_list_fields.entry(fname.to_string()).or_default();
                                for elem in &field.children {
                                    if elem.children.is_empty() {
                                        let v = elem.text.trim();
                                        if v.starts_with('@') {
                                            *fx_at_params.entry(v.to_string()).or_default() += 1;
                                        }
                                        map.entry("<direct_text>".to_string()).or_default().add(v);
                                    } else {
                                        for c in &elem.children {
                                            if let Some(k) = c.attribute("name") {
                                                let v = c.text.trim();
                                                if v.starts_with('@') {
                                                    *fx_at_params
                                                        .entry(v.to_string())
                                                        .or_default() += 1;
                                                }
                                                map.entry(k.to_string()).or_default().add(v);
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            } else if trimmed.starts_with('!') && !trimmed.contains("Character Specification for") {
                if let Ok(spec) = fmt_swtor::fxspec::parse(trimmed) {
                    prt_count += 1;
                    for line in trimmed.lines() {
                        let l = line.trim();
                        if l.starts_with('[') && l.ends_with(']') {
                            *prt_sections.entry(l.to_string()).or_default() += 1;
                        }
                    }
                    for (k, v) in &spec.properties {
                        prt_props.entry(k.clone()).or_default().add(v);
                    }
                }
            } else if trimmed.starts_with("<Appearance") {
                appearance_count += 1;
                if let Ok(root) = fmt_swtor::mat::read_xml(trimmed)
                    && let Some(sub_list) = root.child("SubAppearanceList")
                {
                    for sub in &sub_list.children {
                        for ch in &sub.children {
                            if ch.name.eq_ignore_ascii_case("AppearanceActionList") {
                                for act in &ch.children {
                                    for af in &act.children {
                                        app_act_tags
                                            .entry(af.name.clone())
                                            .or_default()
                                            .add(&af.text);
                                    }
                                }
                            } else {
                                app_sub_tags
                                    .entry(ch.name.clone())
                                    .or_default()
                                    .add(&ch.text);
                            }
                        }
                    }
                }
            } else if trimmed.starts_with("<aam") || trimmed.contains("<aam>") {
                aam_count += 1;
                if let Ok(root) = fmt_swtor::mat::read_xml(trimmed) {
                    for ch in &root.children {
                        aam_tags
                            .entry(ch.name.clone())
                            .or_default()
                            .add(&format!("children={}", ch.children.len()));
                        if ch.name == "actions" {
                            for act in &ch.children {
                                for (ak, av) in &act.attributes {
                                    aam_tags.entry(format!("action@{ak}")).or_default().add(av);
                                }
                                for ac in &act.children {
                                    aam_tags
                                        .entry(format!("action/{}", ac.name))
                                        .or_default()
                                        .add(&ac.text);
                                    for (ak, av) in &ac.attributes {
                                        aam_tags
                                            .entry(format!("action/{}@{}", ac.name, ak))
                                            .or_default()
                                            .add(av);
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    let _ = writeln!(
        out,
        "SCANNED {} archives: {} .fxspec, {} .prt, {} <Appearance>, {} <aam>",
        tor_files.len(),
        fxspec_count,
        prt_count,
        appearance_count,
        aam_count
    );

    let _ = writeln!(out, "\n=== _FXSPEC CLASSES ===");
    for (k, c) in &fx_classes {
        let _ = writeln!(out, "  {:40} {c}", k);
    }

    let _ = writeln!(out, "\n=== _FXSPEC TOP-LEVEL SCALARS ===");
    for (k, tr) in &fx_top_scalars {
        let _ = writeln!(
            out,
            "  {:40} count={:6} {}",
            k,
            tr.count,
            tr.format_samples(6)
        );
    }

    let _ = writeln!(out, "\n=== _FXSPEC LISTS & EVERY CHILD FIELD ===");
    for (list_name, total_elems) in &fx_list_counts {
        let _ = writeln!(out, "\nLIST {} (elements={}):", list_name, total_elems);
        if let Some(fields) = fx_list_fields.get(list_name) {
            for (fk, tr) in fields {
                let _ = writeln!(
                    out,
                    "  {:42} count={:6} {}",
                    fk,
                    tr.count,
                    tr.format_samples(8)
                );
            }
        }
    }

    let _ = writeln!(out, "\n=== _FXSPEC @PARAM TOKENS ===");
    let mut params: Vec<_> = fx_at_params.iter().collect();
    params.sort_by(|a, b| b.1.cmp(a.1));
    for (k, c) in params {
        let _ = writeln!(out, "  {:40} {c}", k);
    }

    let _ = writeln!(out, "\n=== .PRT SECTIONS ===");
    for (k, c) in &prt_sections {
        let _ = writeln!(out, "  {:40} {c}", k);
    }

    let _ = writeln!(
        out,
        "\n=== .PRT ALL PROPERTIES ({} distinct keys) ===",
        prt_props.len()
    );
    for (k, tr) in &prt_props {
        let _ = writeln!(
            out,
            "  {:42} count={:6} {}",
            k,
            tr.count,
            tr.format_samples(8)
        );
    }

    let _ = std::fs::write(out_dir.join("fxspec_prt_census.txt"), out);

    let mut anim_out = String::new();
    let _ = writeln!(
        anim_out,
        "APPEARANCE ({appearance_count}) & AAM ({aam_count}) CENSUS"
    );
    let _ = writeln!(anim_out, "\n=== <SubAppearance> CHILD TAGS ===");
    for (k, tr) in &app_sub_tags {
        let _ = writeln!(
            anim_out,
            "  {:42} count={:6} {}",
            k,
            tr.count,
            tr.format_samples(8)
        );
    }
    let _ = writeln!(anim_out, "\n=== <AppearanceAction> CHILD TAGS ===");
    for (k, tr) in &app_act_tags {
        let _ = writeln!(
            anim_out,
            "  {:42} count={:6} {}",
            k,
            tr.count,
            tr.format_samples(8)
        );
    }
    let _ = writeln!(anim_out, "\n=== <aam> TAGS & ATTRIBUTES ===");
    for (k, tr) in &aam_tags {
        let _ = writeln!(
            anim_out,
            "  {:42} count={:6} {}",
            k,
            tr.count,
            tr.format_samples(8)
        );
    }
    let _ = std::fs::write(out_dir.join("anim_appearance_census.txt"), anim_out);
}

fn main() {
    let out_dir = std::env::args()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    std::fs::create_dir_all(&out_dir).expect("create out_dir");

    let game_dir = PathBuf::from(std::env::var("OPENHERO_GAME_DIR").unwrap_or_else(|_| {
        "/run/media/system/SSD2/Games/Steamlibrary/steamapps/common/Star Wars - The Old Republic"
            .to_string()
    }));

    let id_to_name = load_emu_names();
    eprintln!("loaded {} emu field names", id_to_name.len());
    let install = Install::open(&game_dir).expect("open SWTOR install");
    run_schema_census(&install, &id_to_name, &out_dir);
    eprintln!("schema done");
    run_epp_census(&install, &id_to_name, &out_dir);
    eprintln!("epp census done");
    run_fxspec_prt_census(&game_dir, &out_dir);
    eprintln!("fxspec/prt/anim census done");
}
