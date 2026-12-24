//! Complete multi-pass census across all `hyd.*` records in the live SWTOR
//! install. Enumerates every distinct field ID across all nesting depths,
//! every event name, every action name and argument pattern, every condition
//! operator and value pattern, every `hydObjectType`, and every
//! `hydTriggerBlock` value shape with exact counts.
//!
//! Usage:
//!   cargo run --release -p cli --example hyd_full_census -- [output_path]

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::PathBuf;

use fmt_swtor::gom::fields::{Field, Value};
use swtor_world::catalog::PrototypeCatalog;

const SCRIPT_MAP: u64 = 0x4000_0001_e389_e2e3;
const HOOK: u64 = 0x4000_0001_e3c4_5ddd;
const GROUPS: u64 = 0x4000_0001_e52e_3b17;
const TRIGGER_BLOCK: u64 = 0x4000_0002_c13a_aad0;
const ACTION_BLOCKS: u64 = 0x4000_0001_e52e_42ef;
const ACTION_TIME: u64 = 0x4000_0001_e9b9_3dcd;
const CONDITION_BLOCK: u64 = 0x4000_0001_e52e_4395;
const CONDITION_WEIGHT: u64 = 0x4000_0005_7fee_a290;
const ACTIONS: u64 = 0x4000_0001_e534_715a;
const ACTION_NAME: u64 = 0x4000_0001_e534_6fa0;
const ACTION_VALUE: u64 = 0x4000_0001_e534_6faf;
const SUBJECT: u64 = 0x4000_001c_ed10_e6a4;
const IGNORE: u64 = 0x4000_0003_b970_d7ce;
const CONDITION_NOT: u64 = 0x4000_0002_9014_4511;
const CONDITION_LIST: u64 = 0x4000_0002_9e1f_7013;
const CONDITION_OP: u64 = 0x4000_0002_9e1f_7025;
const COMPILED_COND: u64 = 0x4000_0034_bc12_6750;
const TOOLBOX: u64 = 0x4000_001c_ed10_e6a0;
const TOOLBOX_FQN: u64 = 0x4000_0002_080c_e2d2;
const TOOLBOX_HINT: u64 = 0x4000_0002_080c_e2f1;
const OBJECT_TYPE: u64 = 0x4000_0002_f21c_80b6;
const TAG: u64 = 0x4000_0043_d5fb_02d0;
const COMPILED_ID_LIST: u64 = 0x4000_001c_ed10_e6a5;
const SCRIPT_FQN: u64 = 0x4000_000a_4e63_e81c;
const NO_SUBJECT: i64 = -7_813_765_306_377_090_648;

fn known_field_name(id: u64) -> &'static str {
    match id {
        SCRIPT_MAP => "hydScriptMap",
        HOOK => "hydHook",
        GROUPS => "hydScriptBlocks",
        TRIGGER_BLOCK => "hydTriggerBlock",
        ACTION_BLOCKS => "hydActionBlocks",
        ACTION_TIME => "hydActionTime",
        CONDITION_BLOCK => "hydConditionBlock",
        CONDITION_WEIGHT => "hydConditionWeight",
        ACTIONS => "hydActions",
        ACTION_NAME => "hydAction",
        ACTION_VALUE => "hydValue",
        SUBJECT => "hydObject",
        IGNORE => "hydIgnore",
        CONDITION_NOT => "hydConditionNot",
        CONDITION_LIST => "hydConditions",
        CONDITION_OP => "hydConditionOperator",
        COMPILED_COND => "hydCompiledConditionList",
        TOOLBOX => "hydToolbox",
        TOOLBOX_FQN => "hydFQN",
        TOOLBOX_HINT => "hydHintID",
        OBJECT_TYPE => "hydObjectType",
        TAG => "hydTag",
        COMPILED_ID_LIST => "hydCompiledIdList",
        SCRIPT_FQN => "hydScriptFQN",
        0x4000_0002_bb83_598f => "hydTriggerInstigatedByPlayer",
        0x4000_0002_bb83_5990 => "hydTriggerInstigatedByCompanion",
        0x4000_0002_bb83_5991 => "hydTriggerInstigatedByNpc",
        0x4000_0002_bb83_5992 => "hydTriggerInstigatedByCustom",
        0x4000_0002_bb83_5993 => "hydTriggerCustomInstigators",
        0x4000_0002_bb83_5994 => "hydTriggerDeactivateForInstigatorOnly",
        0x4000_0002_bb83_5995 => "hydTriggerReactivateAfterTimer",
        0x4000_0002_bb83_5996 => "hydTriggerReactivateTime",
        0x4000_0005_6451_3cfb => "hydTriggerDeactivateFor",
        0x4000_0002_eeb9_d0ae => "hydObjectSearchScope",
        0x4000_004f_8364_8418 => "hydFireAllPassingBlocks",
        0x4000_0002_c1e8_9e13 => "hydWait",
        0x4000_0027_9756_f193 => "hydQueueObject",
        0x4000_0043_8bc8_1b80 => "hydOptionIntValues",
        0x4000_0043_8bc8_1b81 => "hydOptionStringValues",
        0x4000_0043_8bc8_1b82 => "hydOptionIdValues",
        0x4000_0043_8bc8_1b83 => "hydOptionFloatValues",
        0x4000_03d2_8484_f770 => "hydOptionBoolValues",
        0x4000_03d2_88e5_e090 => "hydOptionStringToStringMaps",
        0x4000_000c_d6b8_0e69 => "hydIsSpace",
        0x4000_0002_a918_9c1a => "hydConditionSubBlocks",
        _ => "-",
    }
}

fn value_kind(v: &Value) -> &'static str {
    match v {
        Value::Ref(_) => "ref",
        Value::Int(_) => "int",
        Value::Bool(_) => "bool",
        Value::Float(_) => "float",
        Value::Enum(_) => "enum",
        Value::Str(_) => "str",
        Value::List(_) => "list",
        Value::Map(_) => "map",
        Value::Object(_) => "object",
        Value::Ref2(_) => "ref2",
        Value::Vec3(_) => "vec3",
        Value::Time(_) => "time",
    }
}

fn short_val(v: &Value) -> String {
    match v {
        Value::Str(s) => {
            let t: String = s.chars().take(60).collect();
            format!("{t:?}")
        }
        Value::List(items) => format!("list(len={})", items.len()),
        Value::Map(items) => format!("map(len={})", items.len()),
        Value::Object(fields) => format!("object(fields={})", fields.len()),
        Value::Ref(r) => format!("ref(0x{r:016x})"),
        Value::Ref2(r) => format!("ref2(0x{r:016x})"),
        Value::Int(i) => format!("{i}"),
        Value::Bool(b) => format!("{b}"),
        Value::Float(f) => format!("{f:.4}"),
        Value::Enum(e) => format!("enum({e})"),
        Value::Vec3(a) => format!("vec3({:.2},{:.2},{:.2})", a[0], a[1], a[2]),
        Value::Time(t) => format!("time({t})"),
    }
}

fn get(fields: &[Field], id: u64) -> Option<&Value> {
    fields.iter().find(|f| f.id == id).map(|f| &f.value)
}

fn objects(v: Option<&Value>) -> Vec<&[Field]> {
    match v {
        Some(Value::List(items)) => items
            .iter()
            .filter_map(|i| match i {
                Value::Object(f) => Some(f.as_slice()),
                _ => None,
            })
            .collect(),
        _ => vec![],
    }
}

#[derive(Default)]
struct FieldInfo {
    count: usize,
    kinds: BTreeMap<&'static str, usize>,
    paths: BTreeSet<String>,
    samples: Vec<String>,
}

fn walk_fields(
    fields: &[Field],
    path: &str,
    map: &mut BTreeMap<u64, FieldInfo>,
    total_fields: &mut usize,
) {
    for f in fields {
        *total_fields += 1;
        let info = map.entry(f.id).or_default();
        info.count += 1;
        *info.kinds.entry(value_kind(&f.value)).or_default() += 1;
        if info.paths.len() < 12 {
            info.paths.insert(path.to_string());
        }
        if info.samples.len() < 4 {
            let sv = short_val(&f.value);
            if !info.samples.contains(&sv) {
                info.samples.push(sv);
            }
        }
        let child_path = format!("{path}/{:016x}", f.id);
        walk_value(&f.value, &child_path, map, total_fields);
    }
}

fn walk_value(v: &Value, path: &str, map: &mut BTreeMap<u64, FieldInfo>, total_fields: &mut usize) {
    match v {
        Value::Object(fields) => walk_fields(fields, path, map, total_fields),
        Value::List(items) => {
            let p = format!("{path}[]");
            for item in items {
                walk_value(item, &p, map, total_fields);
            }
        }
        Value::Map(entries) => {
            let pk = format!("{path}{{k}}");
            let pv = format!("{path}{{v}}");
            for (k, val) in entries {
                walk_value(k, &pk, map, total_fields);
                walk_value(val, &pv, map, total_fields);
            }
        }
        _ => {}
    }
}

fn classify_arg(raw: &str, resolved: &str, was_toolbox: bool) -> &'static str {
    let t = raw.trim();
    if t.is_empty() {
        return "<empty>";
    }
    if was_toolbox {
        if resolved.starts_with("qst.") {
            return "toolbox:qst.*";
        } else if resolved.starts_with("npc.") {
            return "toolbox:npc.*";
        } else if resolved.starts_with("plc.") {
            return "toolbox:plc.*";
        } else if resolved.starts_with("cnv.") {
            return "toolbox:cnv.*";
        } else if resolved.starts_with("hyd.") {
            return "toolbox:hyd.*";
        } else if resolved.starts_with("enc.") {
            return "toolbox:enc.*";
        } else if resolved.starts_with("spn.") {
            return "toolbox:spn.*";
        } else if resolved.starts_with("itm.") {
            return "toolbox:itm.*";
        } else if resolved.starts_with("abl.") {
            return "toolbox:abl.*";
        } else if resolved.starts_with("cdx.") {
            return "toolbox:cdx.*";
        } else if resolved.starts_with("mpn.") {
            return "toolbox:mpn.*";
        } else if resolved.starts_with("trn.") {
            return "toolbox:trn.*";
        } else {
            return "toolbox:other";
        }
    }
    if t.eq_ignore_ascii_case("true") || t.eq_ignore_ascii_case("false") {
        return "bool";
    }
    if t.parse::<i64>().is_ok() {
        return "int";
    }
    if t.parse::<f64>().is_ok() {
        return "float";
    }
    if t.starts_with("cnv.") {
        return "str:cnv.*";
    }
    if t.starts_with("qst.") {
        return "str:qst.*";
    }
    if t.starts_with("hyd.") {
        return "str:hyd.*";
    }
    if t.starts_with("abl.") {
        return "str:abl.*";
    }
    if t.starts_with("itm.") {
        return "str:itm.*";
    }
    if t.starts_with("tag.") {
        return "str:tag.*";
    }
    if t.starts_with("cnd.") {
        return "str:cnd.*";
    }
    if t.starts_with("cdx.") {
        return "str:cdx.*";
    }
    if t.starts_with("ep.") || t.starts_with("epp.") || t.starts_with("vfx.") {
        return "str:vfx/epp.*";
    }
    if t.starts_with("snd.") || t.starts_with("sfx.") || t.starts_with("mus.") {
        return "str:audio.*";
    }
    if t.contains(',') {
        return "str:csv";
    }
    if t.contains(':') {
        return "str:colon";
    }
    if t.contains('.') {
        return "str:dotted";
    }
    "str:plain"
}

#[derive(Default)]
struct ActionStats {
    count: usize,
    ignored_count: usize,
    has_subject: usize,
    subject_types: BTreeMap<String, usize>,
    arg_patterns: BTreeMap<&'static str, usize>,
    samples: Vec<String>,
    extra_fields: BTreeMap<String, usize>,
    option_keys: BTreeMap<String, usize>,
}

#[derive(Default)]
struct CondStats {
    count: usize,
    negated_count: usize,
    ignored_count: usize,
    has_subject: usize,
    subject_types: BTreeMap<String, usize>,
    value_patterns: BTreeMap<&'static str, usize>,
    samples: Vec<String>,
    extra_fields: BTreeMap<String, usize>,
}

fn main() {
    let out_path: Option<PathBuf> = std::env::args().nth(1).map(PathBuf::from);
    let root = tor_vfs::Install::find().expect("no SWTOR install");
    let install = tor_vfs::Install::open(&root).expect("open install");
    let catalog = PrototypeCatalog::new(&install);
    let records = catalog.records_starting_with(&install, "hyd.");

    // === PASS 1: Exhaustive recursive field ID discovery ===
    let mut all_fields: BTreeMap<u64, FieldInfo> = BTreeMap::new();
    let mut total_fields_pass1 = 0usize;
    for (_, _, fields) in &records {
        walk_fields(
            &fields.fields,
            "root",
            &mut all_fields,
            &mut total_fields_pass1,
        );
    }

    // === PASS 2: Structured Hydra census ===
    let mut with_script_map = 0usize;
    let mut without_script_map = 0usize;
    let mut script_fqn_present = 0usize;

    let mut events_exact: BTreeMap<String, usize> = BTreeMap::new();
    let mut events_base: BTreeMap<String, usize> = BTreeMap::new();
    let mut event_map_key_vs_hook_mismatch = 0usize;

    let mut trigger_block_count = 0usize;
    let mut trigger_shapes: BTreeMap<String, usize> = BTreeMap::new();
    let mut trigger_field_vals: BTreeMap<u64, BTreeMap<String, usize>> = BTreeMap::new();

    let mut object_types: BTreeMap<i64, (usize, Vec<String>)> = BTreeMap::new();
    let mut toolbox_tags: BTreeMap<String, usize> = BTreeMap::new();
    let mut toolbox_compiled_ids_nonempty = 0usize;
    let mut toolbox_compiled_ids_samples: Vec<String> = vec![];
    let mut toolbox_total_entries = 0usize;
    let mut toolbox_special_keys: BTreeMap<i64, (usize, Vec<String>)> = BTreeMap::new();

    let mut group_total = 0usize;
    let mut group_ignored = 0usize;
    let mut group_weights: BTreeMap<String, usize> = BTreeMap::new();
    let mut group_with_weight = 0usize;

    let mut block_total = 0usize;
    let mut block_ignored = 0usize;
    let mut block_time_nonzero = 0usize;
    let mut block_time_values: BTreeMap<String, usize> = BTreeMap::new();

    let mut action_stats: BTreeMap<String, ActionStats> = BTreeMap::new();
    let mut cond_stats: BTreeMap<String, CondStats> = BTreeMap::new();
    let mut cond_logic_ops: BTreeMap<String, usize> = BTreeMap::new();
    let mut cond_nested_depths: BTreeMap<usize, usize> = BTreeMap::new();
    let mut cond_compiled_count = 0usize;
    let mut cond_not_values: BTreeMap<String, usize> = BTreeMap::new();
    let mut ignore_field_values: BTreeMap<String, usize> = BTreeMap::new();

    for (_, rec_name, fields) in &records {
        if get(&fields.fields, SCRIPT_FQN).is_some() {
            script_fqn_present += 1;
        }
        // Build toolbox lookup for this record
        let mut tb: BTreeMap<i64, (String, Option<i64>)> = BTreeMap::new();
        if let Some(Value::Map(entries)) = get(&fields.fields, TOOLBOX) {
            for (k, v) in entries {
                let (Value::Int(key), Value::Object(vf)) = (k, v) else {
                    continue;
                };
                toolbox_total_entries += 1;
                let fqn = match get(vf, TOOLBOX_FQN) {
                    Some(Value::Str(s)) => s.clone(),
                    _ => String::new(),
                };
                let otype = match get(vf, OBJECT_TYPE) {
                    Some(Value::Enum(e)) => Some(*e),
                    _ => None,
                };
                if let Some(ot) = otype {
                    let entry = object_types.entry(ot).or_insert_with(|| (0, vec![]));
                    entry.0 += 1;
                    if entry.1.len() < 5 && !fqn.is_empty() && !entry.1.contains(&fqn) {
                        entry.1.push(fqn.clone());
                    }
                }
                if let Some(tv) = get(vf, TAG) {
                    let ts = short_val(tv);
                    *toolbox_tags.entry(ts).or_default() += 1;
                }
                if let Some(Value::List(list)) = get(vf, COMPILED_ID_LIST) {
                    if !list.is_empty() {
                        toolbox_compiled_ids_nonempty += 1;
                        if toolbox_compiled_ids_samples.len() < 10 {
                            toolbox_compiled_ids_samples.push(format!(
                                "{rec_name} ({fqn}): len={} first={:?}",
                                list.len(),
                                list.first()
                            ));
                        }
                    }
                }
                tb.insert(*key, (fqn, otype));
            }
        }

        let Some(Value::Map(events)) = get(&fields.fields, SCRIPT_MAP) else {
            without_script_map += 1;
            continue;
        };
        with_script_map += 1;

        for (ek, ev_val) in events {
            let Value::Object(ev) = ev_val else {
                continue;
            };
            let map_key = match ek {
                Value::Str(s) => s.clone(),
                other => format!("{other:?}"),
            };
            let hook_name = match get(ev, HOOK) {
                Some(Value::Str(s)) => s.clone(),
                _ => map_key.clone(),
            };
            if map_key != hook_name {
                event_map_key_vs_hook_mismatch += 1;
            }
            *events_exact.entry(hook_name.clone()).or_default() += 1;
            let base = match hook_name.split_once(':') {
                Some((prefix, _)) => format!("{prefix}:*"),
                None => hook_name.clone(),
            };
            *events_base.entry(base).or_default() += 1;

            // TriggerBlock
            if let Some(Value::Object(tbf)) = get(ev, TRIGGER_BLOCK) {
                trigger_block_count += 1;
                let mut shape_parts: Vec<String> = tbf
                    .iter()
                    .map(|f| format!("{:016x}:{}", f.id, value_kind(&f.value)))
                    .collect();
                shape_parts.sort();
                *trigger_shapes.entry(shape_parts.join(", ")).or_default() += 1;
                for f in tbf {
                    let val_str = match &f.value {
                        Value::List(items) => {
                            let sample: Vec<String> = items.iter().take(3).map(short_val).collect();
                            format!("list(len={}) [{}]", items.len(), sample.join(", "))
                        }
                        other => short_val(other),
                    };
                    let map = trigger_field_vals.entry(f.id).or_default();
                    *map.entry(val_str).or_default() += 1;
                }
            }

            // Groups
            for g in objects(get(ev, GROUPS)) {
                group_total += 1;
                if let Some(iv) = get(g, IGNORE) {
                    group_ignored += 1;
                    *ignore_field_values
                        .entry(format!("group:{}", short_val(iv)))
                        .or_default() += 1;
                }
                if let Some(wv) = get(g, CONDITION_WEIGHT) {
                    group_with_weight += 1;
                    *group_weights.entry(short_val(wv)).or_default() += 1;
                }

                // Conditions (recursive)
                if let Some(Value::Object(cb)) = get(g, CONDITION_BLOCK) {
                    if let Some(wv) = get(cb, CONDITION_WEIGHT) {
                        group_with_weight += 1;
                        *group_weights.entry(short_val(wv)).or_default() += 1;
                    }
                    fn visit_cond(
                        cb: &[Field],
                        depth: usize,
                        tb: &BTreeMap<i64, (String, Option<i64>)>,
                        cond_stats: &mut BTreeMap<String, CondStats>,
                        cond_logic_ops: &mut BTreeMap<String, usize>,
                        cond_nested_depths: &mut BTreeMap<usize, usize>,
                        cond_compiled_count: &mut usize,
                        cond_not_values: &mut BTreeMap<String, usize>,
                        ignore_field_values: &mut BTreeMap<String, usize>,
                        toolbox_special_keys: &mut BTreeMap<i64, (usize, Vec<String>)>,
                    ) {
                        *cond_nested_depths.entry(depth).or_default() += 1;
                        if let Some(Value::Str(op)) = get(cb, CONDITION_OP) {
                            *cond_logic_ops.entry(op.clone()).or_default() += 1;
                        } else {
                            *cond_logic_ops.entry("<none>".into()).or_default() += 1;
                        }
                        if get(cb, COMPILED_COND).is_some() {
                            *cond_compiled_count += 1;
                        }
                        for term in objects(get(cb, CONDITION_LIST)) {
                            let op = match get(term, ACTION_NAME) {
                                Some(Value::Str(s)) => s.clone(),
                                Some(other) => short_val(other),
                                None => "<none>".into(),
                            };
                            let raw_val = match get(term, ACTION_VALUE) {
                                Some(Value::Str(s)) => s.clone(),
                                Some(other) => short_val(other),
                                None => String::new(),
                            };
                            let (resolved, was_tb) =
                                match raw_val.trim().parse::<i64>().ok().and_then(|k| tb.get(&k)) {
                                    Some((name, _)) => (name.clone(), true),
                                    None => (raw_val.clone(), false),
                                };
                            let st = cond_stats.entry(op.clone()).or_default();
                            st.count += 1;
                            if let Some(nv) = get(term, CONDITION_NOT) {
                                let ns = short_val(nv);
                                *cond_not_values.entry(ns).or_default() += 1;
                                if matches!(nv, Value::Str(s) if s.trim().eq_ignore_ascii_case("not"))
                                {
                                    st.negated_count += 1;
                                }
                            }
                            if let Some(iv) = get(term, IGNORE) {
                                *ignore_field_values
                                    .entry(format!("cond_term:{}", short_val(iv)))
                                    .or_default() += 1;
                                if matches!(iv, Value::Bool(true)) {
                                    st.ignored_count += 1;
                                }
                            }
                            if let Some(Value::Int(subj)) = get(term, SUBJECT) {
                                if *subj != NO_SUBJECT {
                                    st.has_subject += 1;
                                    match tb.get(subj) {
                                        Some((_, Some(ot))) => {
                                            *st.subject_types
                                                .entry(format!("type_{ot}"))
                                                .or_default() += 1;
                                        }
                                        Some((_, None)) => {
                                            *st.subject_types
                                                .entry("tb_no_type".into())
                                                .or_default() += 1;
                                        }
                                        None => {
                                            *st.subject_types
                                                .entry(format!("raw_key:0x{:016x}", *subj as u64))
                                                .or_default() += 1;
                                            let sk = toolbox_special_keys
                                                .entry(*subj)
                                                .or_insert_with(|| (0, vec![]));
                                            sk.0 += 1;
                                            if sk.1.len() < 3 {
                                                sk.1.push(format!("cond:{op}"));
                                            }
                                        }
                                    }
                                }
                            }
                            let pat = classify_arg(&raw_val, &resolved, was_tb);
                            *st.value_patterns.entry(pat).or_default() += 1;
                            if st.samples.len() < 4 {
                                let sample = if was_tb {
                                    format!("{raw_val} -> {resolved}")
                                } else {
                                    raw_val.chars().take(60).collect()
                                };
                                if !st.samples.contains(&sample) {
                                    st.samples.push(sample);
                                }
                            }
                            for f in term {
                                if !matches!(
                                    f.id,
                                    ACTION_NAME | ACTION_VALUE | SUBJECT | CONDITION_NOT | IGNORE
                                ) {
                                    *st.extra_fields
                                        .entry(format!("{:016x}:{}", f.id, value_kind(&f.value)))
                                        .or_default() += 1;
                                }
                            }
                        }
                        // Nested condition objects
                        for f in cb {
                            if f.id == CONDITION_LIST {
                                continue;
                            }
                            if let Value::List(items) = &f.value {
                                for item in items {
                                    if let Value::Object(inner) = item {
                                        visit_cond(
                                            inner,
                                            depth + 1,
                                            tb,
                                            cond_stats,
                                            cond_logic_ops,
                                            cond_nested_depths,
                                            cond_compiled_count,
                                            cond_not_values,
                                            ignore_field_values,
                                            toolbox_special_keys,
                                        );
                                    }
                                }
                            }
                        }
                    }
                    visit_cond(
                        cb,
                        0,
                        &tb,
                        &mut cond_stats,
                        &mut cond_logic_ops,
                        &mut cond_nested_depths,
                        &mut cond_compiled_count,
                        &mut cond_not_values,
                        &mut ignore_field_values,
                        &mut toolbox_special_keys,
                    );
                }

                // Action blocks
                for b in objects(get(g, ACTION_BLOCKS)) {
                    block_total += 1;
                    if let Some(iv) = get(b, IGNORE) {
                        block_ignored += 1;
                        *ignore_field_values
                            .entry(format!("block:{}", short_val(iv)))
                            .or_default() += 1;
                    }
                    if let Some(tv) = get(b, ACTION_TIME) {
                        let is_nz = match tv {
                            Value::Float(f) => *f != 0.0,
                            Value::Int(i) => *i != 0,
                            Value::Time(t) => *t != 0,
                            _ => true,
                        };
                        if is_nz {
                            block_time_nonzero += 1;
                        }
                        *block_time_values.entry(short_val(tv)).or_default() += 1;
                    }
                    for act in objects(get(b, ACTIONS)) {
                        let name = match get(act, ACTION_NAME) {
                            Some(Value::Str(s)) => s.clone(),
                            Some(other) => short_val(other),
                            None => "<none>".into(),
                        };
                        let raw_val = match get(act, ACTION_VALUE) {
                            Some(Value::Str(s)) => s.clone(),
                            Some(other) => short_val(other),
                            None => String::new(),
                        };
                        let (resolved, was_tb) =
                            match raw_val.trim().parse::<i64>().ok().and_then(|k| tb.get(&k)) {
                                Some((n, _)) => (n.clone(), true),
                                None => (raw_val.clone(), false),
                            };
                        let st = action_stats.entry(name.clone()).or_default();
                        st.count += 1;
                        if let Some(iv) = get(act, IGNORE) {
                            *ignore_field_values
                                .entry(format!("action:{}", short_val(iv)))
                                .or_default() += 1;
                            if matches!(iv, Value::Bool(true)) {
                                st.ignored_count += 1;
                            }
                        }
                        if let Some(Value::Int(subj)) = get(act, SUBJECT) {
                            if *subj != NO_SUBJECT {
                                st.has_subject += 1;
                                match tb.get(subj) {
                                    Some((_, Some(ot))) => {
                                        *st.subject_types
                                            .entry(format!("type_{ot}"))
                                            .or_default() += 1;
                                    }
                                    Some((_, None)) => {
                                        *st.subject_types
                                            .entry("tb_no_type".into())
                                            .or_default() += 1;
                                    }
                                    None => {
                                        *st.subject_types
                                            .entry(format!("raw_key:0x{:016x}", *subj as u64))
                                            .or_default() += 1;
                                        let sk = toolbox_special_keys
                                            .entry(*subj)
                                            .or_insert_with(|| (0, vec![]));
                                        sk.0 += 1;
                                        if sk.1.len() < 3 {
                                            sk.1.push(format!("act:{name}"));
                                        }
                                    }
                                }
                            }
                        }
                        let pat = classify_arg(&raw_val, &resolved, was_tb);
                        *st.arg_patterns.entry(pat).or_default() += 1;
                        if st.samples.len() < 4 {
                            let sample = if was_tb {
                                format!("{raw_val} -> {resolved}")
                            } else {
                                raw_val.chars().take(60).collect()
                            };
                            if !st.samples.contains(&sample) {
                                st.samples.push(sample);
                            }
                        }
                        for f in act {
                            if !matches!(f.id, ACTION_NAME | ACTION_VALUE | SUBJECT | IGNORE) {
                                *st.extra_fields
                                    .entry(format!("{:016x}:{}", f.id, value_kind(&f.value)))
                                    .or_default() += 1;
                                if let Value::Map(m) = &f.value {
                                    for (mk, mv) in m {
                                        let mks = match mk {
                                            Value::Int(i) => format!("0x{:016x}", *i as u64),
                                            other => short_val(other),
                                        };
                                        *st.option_keys
                                            .entry(format!(
                                                "{:016x}[{mks}]:{}",
                                                f.id,
                                                value_kind(mv)
                                            ))
                                            .or_default() += 1;
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    // === FORMAT REPORT ===
    let mut out = String::with_capacity(128 * 1024);
    writeln!(out, "# Hydra Full Live-Data Census").unwrap();
    writeln!(out, "Total hyd.* records: {}", records.len()).unwrap();
    writeln!(out, "Records with hydScriptMap: {with_script_map}").unwrap();
    writeln!(out, "Records without hydScriptMap: {without_script_map}").unwrap();
    writeln!(out, "Records with hydScriptFQN: {script_fqn_present}").unwrap();
    writeln!(
        out,
        "Total field instances walked (Pass 1): {total_fields_pass1}"
    )
    .unwrap();
    writeln!(
        out,
        "Distinct field IDs across all depths: {}",
        all_fields.len()
    )
    .unwrap();
    writeln!(out, "Total toolbox entries: {toolbox_total_entries}").unwrap();
    writeln!(out, "Total groups: {group_total} (with weight: {group_with_weight}, with hydIgnore: {group_ignored})").unwrap();
    writeln!(out, "Total action blocks: {block_total} (non-zero hydActionTime: {block_time_nonzero}, with hydIgnore: {block_ignored})").unwrap();
    writeln!(out, "Total trigger blocks: {trigger_block_count}").unwrap();
    writeln!(
        out,
        "Event map-key vs hydHook mismatches: {event_map_key_vs_hook_mismatch}"
    )
    .unwrap();

    // Section 1: All distinct field IDs
    writeln!(
        out,
        "\n## 1. All Distinct Field IDs ({} total)",
        all_fields.len()
    )
    .unwrap();
    let mut field_list: Vec<_> = all_fields.iter().collect();
    field_list.sort_by(|a, b| b.1.count.cmp(&a.1.count).then(a.0.cmp(b.0)));
    for (id, info) in &field_list {
        let kinds: Vec<String> = info.kinds.iter().map(|(k, c)| format!("{k}:{c}")).collect();
        let paths: Vec<&str> = info.paths.iter().map(|s| s.as_str()).collect();
        writeln!(
            out,
            "{:>9}  0x{:016x}  {:<26}  kinds=[{}]  paths=[{}]  samples={:?}",
            info.count,
            id,
            known_field_name(**id),
            kinds.join(","),
            paths.join("; "),
            info.samples
        )
        .unwrap();
    }

    // Section 2: Events
    writeln!(
        out,
        "\n## 2. Events — Base Names ({} distinct)",
        events_base.len()
    )
    .unwrap();
    let mut ev_base_list: Vec<_> = events_base.iter().collect();
    ev_base_list.sort_by(|a, b| b.1.cmp(a.1).then(a.0.cmp(b.0)));
    for (name, n) in &ev_base_list {
        writeln!(out, "{n:>8}  {name}").unwrap();
    }

    writeln!(
        out,
        "\n## 2b. Events — Exact Non-Custom Names (total exact distinct = {})",
        events_exact.len()
    )
    .unwrap();
    let mut ev_exact_list: Vec<_> = events_exact
        .iter()
        .filter(|(k, _)| !k.starts_with("On Custom:"))
        .collect();
    ev_exact_list.sort_by(|a, b| b.1.cmp(a.1).then(a.0.cmp(b.0)));
    for (name, n) in &ev_exact_list {
        writeln!(out, "{n:>8}  {name}").unwrap();
    }
    let custom_exact_count = events_exact
        .keys()
        .filter(|k| k.starts_with("On Custom:"))
        .count();
    writeln!(
        out,
        "Distinct On Custom:* exact names: {custom_exact_count}"
    )
    .unwrap();

    // Section 3: hydTriggerBlock
    writeln!(
        out,
        "\n## 3. hydTriggerBlock (0x40000002c13aaad0) — {trigger_block_count} total, {} shapes",
        trigger_shapes.len()
    )
    .unwrap();
    let mut shape_list: Vec<_> = trigger_shapes.iter().collect();
    shape_list.sort_by(|a, b| b.1.cmp(a.1).then(a.0.cmp(b.0)));
    for (shape, n) in &shape_list {
        writeln!(out, "{n:>8}  {shape}").unwrap();
    }
    for (fid, vals) in &trigger_field_vals {
        writeln!(
            out,
            "\n### hydTriggerBlock sub-field 0x{fid:016x} ({} distinct values)",
            vals.len()
        )
        .unwrap();
        let mut vl: Vec<_> = vals.iter().collect();
        vl.sort_by(|a, b| b.1.cmp(a.1).then(a.0.cmp(b.0)));
        for (v, n) in vl.iter().take(40) {
            writeln!(out, "{n:>8}  {v}").unwrap();
        }
        if vl.len() > 40 {
            writeln!(out, "  ... ({} more distinct values)", vl.len() - 40).unwrap();
        }
    }

    // Section 4: hydObjectType
    writeln!(
        out,
        "\n## 4. hydObjectType (0x40000002f21c80b6) — {} distinct values",
        object_types.len()
    )
    .unwrap();
    for (ot, (n, samples)) in &object_types {
        writeln!(out, "{ot:>4}  count={n:<8}  samples={samples:?}").unwrap();
    }

    // Section 4b: Special (non-toolbox) subject keys
    writeln!(
        out,
        "\n## 4b. Unresolved / Special Subject Keys ({} distinct)",
        toolbox_special_keys.len()
    )
    .unwrap();
    let mut sk_list: Vec<_> = toolbox_special_keys.iter().collect();
    sk_list.sort_by(|a, b| b.1.0.cmp(&a.1.0));
    for (k, (n, samples)) in &sk_list {
        writeln!(
            out,
            "{n:>8}  0x{:016x} ({k})  samples={samples:?}",
            **k as u64
        )
        .unwrap();
    }

    // Section 4c: hydTag and hydCompiledIdList
    writeln!(
        out,
        "\n## 4c. Toolbox hydTag ({} distinct values)",
        toolbox_tags.len()
    )
    .unwrap();
    let mut tag_list: Vec<_> = toolbox_tags.iter().collect();
    tag_list.sort_by(|a, b| b.1.cmp(a.1));
    for (v, n) in tag_list.iter().take(30) {
        writeln!(out, "{n:>8}  {v}").unwrap();
    }
    writeln!(
        out,
        "\n## 4d. Toolbox hydCompiledIdList non-empty count: {toolbox_compiled_ids_nonempty}"
    )
    .unwrap();
    for s in &toolbox_compiled_ids_samples {
        writeln!(out, "  {s}").unwrap();
    }

    // Section 5: hydConditionWeight, hydActionTime, hydIgnore, hydConditionNot
    writeln!(
        out,
        "\n## 5a. hydConditionWeight ({} distinct values, {group_with_weight} groups)",
        group_weights.len()
    )
    .unwrap();
    let mut wl: Vec<_> = group_weights.iter().collect();
    wl.sort_by(|a, b| b.1.cmp(a.1));
    for (v, n) in wl.iter().take(30) {
        writeln!(out, "{n:>8}  {v}").unwrap();
    }

    writeln!(
        out,
        "\n## 5b. hydActionTime ({} distinct values, {block_time_nonzero} non-zero blocks)",
        block_time_values.len()
    )
    .unwrap();
    let mut tl: Vec<_> = block_time_values.iter().collect();
    tl.sort_by(|a, b| b.1.cmp(a.1));
    for (v, n) in tl.iter().take(30) {
        writeln!(out, "{n:>8}  {v}").unwrap();
    }

    writeln!(out, "\n## 5c. hydIgnore occurrences").unwrap();
    for (k, n) in &ignore_field_values {
        writeln!(out, "{n:>8}  {k}").unwrap();
    }

    writeln!(out, "\n## 5d. hydConditionNot values").unwrap();
    for (k, n) in &cond_not_values {
        writeln!(out, "{n:>8}  {k}").unwrap();
    }

    // Section 6: Actions (Commands)
    writeln!(
        out,
        "\n## 6. Actions / Commands ({} distinct)",
        action_stats.len()
    )
    .unwrap();
    let mut act_list: Vec<_> = action_stats.iter().collect();
    act_list.sort_by(|a, b| b.1.count.cmp(&a.1.count).then(a.0.cmp(b.0)));
    for (name, st) in &act_list {
        let pats: Vec<String> = st
            .arg_patterns
            .iter()
            .map(|(p, c)| format!("{p}:{c}"))
            .collect();
        let subjs: Vec<String> = st
            .subject_types
            .iter()
            .map(|(t, c)| format!("{t}:{c}"))
            .collect();
        writeln!(
            out,
            "{:>8}  {:<36}  ignored={}  subj={} [{}]  args=[{}]  samples={:?}",
            st.count,
            name,
            st.ignored_count,
            st.has_subject,
            subjs.join(","),
            pats.join(","),
            st.samples
        )
        .unwrap();
        if !st.extra_fields.is_empty() {
            let ef: Vec<String> = st
                .extra_fields
                .iter()
                .map(|(k, c)| format!("{k}:{c}"))
                .collect();
            writeln!(out, "          extra_fields=[{}]", ef.join(", ")).unwrap();
        }
        if !st.option_keys.is_empty() {
            let ok: Vec<String> = st
                .option_keys
                .iter()
                .map(|(k, c)| format!("{k}:{c}"))
                .collect();
            writeln!(out, "          option_keys=[{}]", ok.join(", ")).unwrap();
        }
    }

    // Section 7: Conditions
    writeln!(
        out,
        "\n## 7a. Condition Logic Operators ({} distinct)",
        cond_logic_ops.len()
    )
    .unwrap();
    for (op, n) in &cond_logic_ops {
        writeln!(out, "{n:>8}  {op}").unwrap();
    }
    writeln!(
        out,
        "Condition blocks with compiled postfix list: {cond_compiled_count}"
    )
    .unwrap();
    writeln!(out, "Condition nesting depths: {cond_nested_depths:?}").unwrap();

    writeln!(
        out,
        "\n## 7b. Condition Operators ({} distinct)",
        cond_stats.len()
    )
    .unwrap();
    let mut cond_list: Vec<_> = cond_stats.iter().collect();
    cond_list.sort_by(|a, b| b.1.count.cmp(&a.1.count).then(a.0.cmp(b.0)));
    for (op, st) in &cond_list {
        let pats: Vec<String> = st
            .value_patterns
            .iter()
            .map(|(p, c)| format!("{p}:{c}"))
            .collect();
        let subjs: Vec<String> = st
            .subject_types
            .iter()
            .map(|(t, c)| format!("{t}:{c}"))
            .collect();
        writeln!(
            out,
            "{:>8}  {:<36}  neg={}  ignored={}  subj={} [{}]  vals=[{}]  samples={:?}",
            st.count,
            op,
            st.negated_count,
            st.ignored_count,
            st.has_subject,
            subjs.join(","),
            pats.join(","),
            st.samples
        )
        .unwrap();
        if !st.extra_fields.is_empty() {
            let ef: Vec<String> = st
                .extra_fields
                .iter()
                .map(|(k, c)| format!("{k}:{c}"))
                .collect();
            writeln!(out, "          extra_fields=[{}]", ef.join(", ")).unwrap();
        }
    }

    if let Some(p) = out_path {
        if let Some(parent) = p.parent() {
            std::fs::create_dir_all(parent).expect("create output dir");
        }
        std::fs::write(&p, &out).expect("write report");
        eprintln!(
            "Wrote {} bytes ({} records, {} distinct field IDs, {} base events, {} actions, {} condition ops) to {}",
            out.len(),
            records.len(),
            all_fields.len(),
            events_base.len(),
            action_stats.len(),
            cond_stats.len(),
            p.display()
        );
    } else {
        print!("{out}");
    }
}
