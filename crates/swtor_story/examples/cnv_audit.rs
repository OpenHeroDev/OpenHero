//! Every conversation in the install, read against what OpenHero's cutscene
//! code handles.
//!
//! The Director (`crates/swtor_world/src/cutscene.rs`) applies a fixed list of
//! timeline actions, understands two track conditions, resolves actor slots
//! through three constants, and only loads the stages a conversation names in
//! its own lists. This example reads all 17,000 conversations and reports what
//! falls outside those assumptions, so a gap shows up before it shows up in
//! game.
//!
//! Run: `OPENHERO_GAME_DIR=<install> cargo run -p swtor_world --release
//! --example cnv_audit`

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;

use fmt_swtor::cnv::{self, Conversation};
use fmt_swtor::gom::fields::{Field, Fields, Value};
use fmt_swtor::gom::prototype;
use fmt_swtor::stg;
use swtor_world::catalog::PrototypeCatalog;
use tor_vfs::Install;

/// The timeline action names `Director::apply_action` acts on.
const HANDLED_ACTIONS: &[&str] = &[
    "Set Camera",
    "Move Camera",
    "Pan Camera",
    "Blend Camera",
    "Set Mark",
    "Play Animation",
    "Queue Animation",
    "Set Posture",
    "Snap To Posture",
    "Set Look At",
    "Set Target",
    "Hide Actor",
    "Fade to Black",
    "Fade from Black",
    "Play Music",
    "Play Camera Shake",
    "Change Hologram Mode",
    "Move Camera To Mark",
    "Equip Weapon",
    "Hide Helmet",
    "Play SFX",
    "Play SFX From Camera",
    "Start Looping Sound",
    "Stop Looping Sound",
    "Play VFX",
    "Play Targeted VFX",
    "Stop Character VFX",
    "Play Appearance",
    "Set Dyn Piece Visible",
    "Set Dyn Piece Invisible",
    "Pop Weapon In",
    "Pop Weapon Out",
    "Scale Actor",
    "Start Custom Camera Shake",
    "Stop Custom Camera Shake",
    "Fade to Color",
    "Fade from Color",
];

/// The action names `Director::apply_action` treats as a camera instruction.
const CAMERA_ACTIONS: &[&str] = &["Set Camera", "Move Camera", "Pan Camera", "Blend Camera"];

/// The track condition kinds `Timeline::matches` understands.
const HANDLED_CONDITIONS: &[&str] = &["Is Class", "Is Gender", "Is Faction", "Is Weapon Type"];

/// The class predicate references `cnv::parse_classes` maps to a class name.
const CLASS_REFS: &[(u64, &str)] = &[
    (cnv::CLASS_REF_JEDI_KNIGHT, "jedi_knight"),
    (cnv::CLASS_REF_JEDI_WIZARD, "jedi_wizard"),
    (cnv::CLASS_REF_TROOPER, "trooper"),
    (cnv::CLASS_REF_SMUGGLER, "smuggler"),
    (cnv::CLASS_REF_SITH_WARRIOR, "sith_warrior"),
    (cnv::CLASS_REF_SITH_SORCERER, "sith_sorcerer"),
    (cnv::CLASS_REF_BOUNTY_HUNTER, "bounty_hunter"),
    (cnv::CLASS_REF_SPY, "spy"),
];

/// Where to stop printing examples of one finding.
const EXAMPLES: usize = 6;

#[derive(Default)]
struct Report {
    /// The arguments and parameters of the rare actions, by kind.
    rare_args: BTreeMap<(String, String), usize>,
    /// Timeline action names, every track counted.
    actions: BTreeMap<String, usize>,
    /// Track condition names (kind, argument).
    conditions: BTreeMap<(String, String), usize>,
    /// `start=` and other keys carried by each action's parameters.
    params: BTreeMap<(String, String), usize>,
    /// Condition-stream references seen on nodes.
    stream_refs: BTreeMap<u64, usize>,
    /// Actor slots actions name: `player`, `speaker`, `listener`, `cast`,
    /// `unresolved`.
    slots: BTreeMap<String, usize>,
    /// Unresolved slot ids with the conversations that use them.
    unresolved: BTreeMap<i64, String>,
    /// Camera instruction argument shapes.
    camera_args: BTreeMap<String, usize>,
    /// Example arguments of a `Move Camera To Mark` action.
    move_args: BTreeMap<String, usize>,
    /// Action kinds that name an actor slot the cast does not have.
    slot_kinds: BTreeMap<String, usize>,
    /// Example parameters of a `Set Camera` action.
    set_params: BTreeMap<String, usize>,
    /// Keyframes with no timestamp, by the first action on them.
    absent_time: BTreeMap<String, usize>,
    /// Node camera instructions (the fallback path).
    node_camera: BTreeMap<String, usize>,
    /// Actor slot ids no cast entry names, with counts.
    slot_ids: BTreeMap<i64, usize>,
    /// Lines whose node has nothing after it.
    line_dead_ends: usize,
    /// Lines in nodes with no timeline field at all.
    no_timeline_nodes: usize,
    /// Player lines: no speaker.
    player_lines: usize,
    /// Beats with a timeline but no line and no speaker.
    silent_beats: usize,
    /// Every node walked.
    nodes_total: usize,
    /// `Set Look At` arguments.
    look_at: BTreeMap<String, usize>,
    /// `Hide Actor` arguments and flags.
    hide: BTreeMap<String, usize>,
    /// Fade arguments.
    fades: BTreeMap<String, usize>,
    /// `Play Music` cues.
    music: BTreeMap<String, usize>,
    /// `Set Posture` arguments.
    posture: BTreeMap<String, usize>,
    /// `Snap To Posture` arguments.
    snap_posture: BTreeMap<String, usize>,
    /// `Equip Weapon` arguments, flags and parameters.
    equip_weapon: BTreeMap<String, usize>,
    /// `Hide Helmet` arguments, flags and parameters.
    hide_helmet: BTreeMap<String, usize>,
    /// `Play Animation` / `Queue Animation` arguments, by last segment.
    gesture_stems: BTreeMap<String, usize>,
    /// The stored type of a keyframe's timestamp.
    kf_time: BTreeMap<&'static str, usize>,
    /// Stage names that do not read as a stage object.
    missing_stages: BTreeMap<String, usize>,
    /// `stage:mark` camera instructions whose mark the stage lacks.
    missing_marks: BTreeMap<String, usize>,
    /// Camera stages the conversation's own stage lists do not mention.
    unlisted_camera_stages: BTreeMap<String, usize>,
    /// Conversations whose stage lists name more than one stage.
    multi_stage: usize,
    /// Conversations with no stage name at all.
    no_stage: usize,
    /// Stage groups whose mark is not on the stage, and groups with several
    /// player slots.
    missing_group_marks: BTreeMap<String, usize>,
    /// Nodes whose lines carry no timeline (they never advance on their own).
    line_without_timeline: usize,
    /// Nodes whose timeline has no keyframes.
    empty_tracks: usize,
    /// Nodes whose timelines carry something that is not a track.
    foreign_track_items: usize,
    /// Nodes with more than one track.
    multi_track: usize,
    /// Keyframes with a negative time, and a timeline whose timestamps do not
    /// rise.
    negative_times: usize,
    /// `start=` values at or past the node's last timestamp.
    late_gestures: usize,
    /// Conversations whose nodes loop back on themselves.
    cyclic: usize,
    /// Conversations with no root node.
    rootless: usize,
    /// Node numbers that appear in two node maps of one conversation.
    duplicate_nodes: usize,
    /// Nodes whose `next` leads nowhere.
    dangling: usize,
    /// Nodes whose speaker is not in the cast map.
    unnamed_speaker: usize,
    /// Conversations whose cast holds more than one `npc.` entry.
    multi_npc_cast: usize,
    /// Conversations with a `listener` field anywhere.
    with_listener: usize,
    /// Stages seen, and how many carry `auto.` camera templates.
    stages_seen: usize,
    stages_with_auto: usize,
    auto_templates: BTreeMap<String, usize>,
}

/// Actions too rare to read from a sample; their arguments are listed whole.
const RARE_ACTIONS: &[&str] = &[
    "Fade to Overlay",
    "Fade from Overlay",
    "Play WeaponType Animation",
    "Set Polymorph State",
    "Take Taxi Route",
    "Unlock Taxi Destination",
    "Show Taxi UI",
    "Play Class Animation",
    "Play Ambient",
];

fn main() {
    let root = std::env::var("OPENHERO_GAME_DIR")
        .ok()
        .map(PathBuf::from)
        .or_else(Install::find)
        .unwrap_or_else(|| {
            eprintln!("no game install found; set OPENHERO_GAME_DIR");
            std::process::exit(1)
        });
    let install = Install::open(&root).unwrap_or_else(|e| {
        eprintln!("install {}: {e}", root.display());
        std::process::exit(1)
    });
    let catalog = PrototypeCatalog::new(&install);
    let all = conversations(&install);
    println!("{} conversations decoded", all.len());

    let mut report = Report::default();
    let mut stage_cache: HashMap<String, Option<stg::Stage>> = HashMap::new();
    let mut vanished = 0usize;

    for (name, c) in &all {
        if let Some(fields) = lookup(&catalog, &install, name) {
            raw_walk(&fields.fields, &mut report, c, name);
        } else {
            vanished += 1;
        }
        conversation_checks(&catalog, &install, &mut stage_cache, &mut report, name, c);
    }
    if vanished > 0 {
        println!("{vanished} conversations could not be read back by name");
    }

    print(&report, &catalog, &install);
}

/// Every conversation prototype in the install, decoded.
fn conversations(i: &Install) -> Vec<(String, Conversation)> {
    let mut out = vec![];
    for h in &i.sweep_order() {
        let Some(Ok(head)) = i.read_hash_prefix(*h, 4) else {
            continue;
        };
        if &head[..] != prototype::MAGIC {
            continue;
        }
        let Some(Ok(bytes)) = i.read_hash(*h) else {
            continue;
        };
        let Ok(node) = prototype::read(&bytes) else {
            continue;
        };
        if node.kind() != "cnv" {
            continue;
        }
        if let Some(c) = node.decode().ok().and_then(|f| cnv::read(&f)) {
            out.push((node.name.to_string(), c));
        }
    }
    out
}

fn lookup(catalog: &PrototypeCatalog, install: &Install, name: &str) -> Option<Fields> {
    catalog.fields_by_name(install, name).ok()
}

fn get(fields: &[Field], id: u64) -> Option<&Value> {
    fields.iter().find(|f| f.id == id).map(|f| &f.value)
}

fn text(fields: &[Field], id: u64) -> &str {
    match get(fields, id) {
        Some(Value::Str(s)) => s.as_str(),
        _ => "",
    }
}

/// One action as stored.
struct Action<'a> {
    kind: &'a str,
    arg: &'a str,
    actor: i64,
    params: &'a str,
    flag: Option<bool>,
}

fn action(fields: &[Field]) -> Option<Action<'_>> {
    let kind = match get(fields, cnv::ACTION_NAME) {
        Some(Value::Str(s)) => s.as_str(),
        _ => return None,
    };
    Some(Action {
        kind,
        arg: text(fields, cnv::ACTION_ARG),
        actor: match get(fields, cnv::ACTION_ACTOR) {
            Some(Value::Int(i)) => *i,
            _ => 0,
        },
        params: text(fields, cnv::ACTION_PARAMS),
        flag: match get(fields, cnv::ACTION_FLAG) {
            Some(Value::Bool(b)) => Some(*b),
            _ => None,
        },
    })
}

/// Every node object in a conversation, from the node maps.
fn nodes_in<'a>(fields: &'a [Field], out: &mut Vec<&'a [Field]>) {
    for top in fields {
        let Value::Map(entries) = &top.value else {
            continue;
        };
        if top.id == cnv::LINKS || top.id == cnv::ROOT {
            continue;
        }
        for (_, v) in entries {
            if let Value::Object(f) = v
                && get(f, cnv::NEXT).is_some()
            {
                out.push(f.as_slice());
            }
        }
    }
}

fn raw_walk(fields: &[Field], report: &mut Report, c: &Conversation, name: &str) {
    let mut nodes = vec![];
    nodes_in(fields, &mut nodes);
    for node in &nodes {
        // Condition stream references: the four mapped class predicates or
        // something the reader skips.
        if let Some(Value::List(items)) = get(node, cnv::CONDITION_STREAM) {
            for item in items {
                if let Value::Ref(id) | Value::Ref2(id) = item {
                    *report.stream_refs.entry(*id).or_default() += 1;
                }
            }
        }
        let timelines = match get(node, cnv::TIMELINES) {
            Some(Value::List(tracks)) => Some(tracks),
            _ => None,
        };
        let no_timelines = timelines.is_none();
        let mut track_count = 0;
        for item in timelines.into_iter().flatten() {
            let Value::Object(track) = item else {
                report.foreign_track_items += 1;
                continue;
            };
            let keyframes = match get(track.as_slice(), cnv::TRACK_KEYFRAMES) {
                Some(Value::List(l)) => l,
                _ => {
                    report.foreign_track_items += 1;
                    continue;
                }
            };
            track_count += 1;
            if keyframes.is_empty() {
                report.empty_tracks += 1;
            }
            if let Some(Value::Object(conditions)) = get(track.as_slice(), cnv::TRACK_CONDITIONS)
                && let Some(Value::List(list)) = get(conditions, cnv::TRACK_COND_LIST)
            {
                for cond in list {
                    let Value::Object(cf) = cond else { continue };
                    if let Some(a) = action(cf) {
                        *report
                            .conditions
                            .entry((a.kind.to_string(), a.arg.to_string()))
                            .or_default() += 1;
                    }
                }
            }
            for kf in keyframes {
                let Value::Object(kf) = kf else { continue };
                let kind = match get(kf, cnv::KEYFRAME_TIME) {
                    Some(Value::Float(_)) => "float",
                    Some(Value::Int(_)) => "int",
                    Some(Value::Time(_)) => "time",
                    Some(_) => "other",
                    None => "absent",
                };
                *report.kf_time.entry(kind).or_default() += 1;
                if kind == "absent" {
                    let first = match get(kf, cnv::KEYFRAME_ACTIONS) {
                        Some(Value::List(list)) => list
                            .iter()
                            .find_map(|x| match x {
                                Value::Object(f) => action(f),
                                _ => None,
                            })
                            .map(|a| a.kind.to_string())
                            .unwrap_or_else(|| "(no action)".into()),
                        _ => "(no action)".into(),
                    };
                    *report.absent_time.entry(first).or_default() += 1;
                }
                if let Some(Value::Float(t)) = get(kf, cnv::KEYFRAME_TIME)
                    && *t < 0.0
                {
                    report.negative_times += 1;
                }
                let Some(Value::List(actions)) = get(kf, cnv::KEYFRAME_ACTIONS) else {
                    continue;
                };
                for act in actions {
                    let Value::Object(af) = act else { continue };
                    let Some(a) = action(af) else { continue };
                    *report.actions.entry(a.kind.to_string()).or_default() += 1;
                    for part in a.params.split(';') {
                        if let Some((k, _)) = part.split_once('=') {
                            *report
                                .params
                                .entry((a.kind.to_string(), k.trim().to_string()))
                                .or_default() += 1;
                        }
                    }
                    if a.actor == cnv::ACTOR_PLAYER {
                        *report.slots.entry("player".into()).or_default() += 1;
                    } else if a.actor == cnv::ACTOR_PLAYER_2 {
                        *report.slots.entry("player 2".into()).or_default() += 1;
                    } else if a.actor == cnv::ACTOR_PLAYER_3 {
                        *report.slots.entry("player 3".into()).or_default() += 1;
                    } else if a.actor == cnv::ACTOR_PLAYER_4 {
                        *report.slots.entry("player 4".into()).or_default() += 1;
                    } else if a.actor == cnv::ACTOR_CC_1 {
                        *report.slots.entry("cc 1".into()).or_default() += 1;
                    } else if a.actor == cnv::ACTOR_CC_2 {
                        *report.slots.entry("cc 2".into()).or_default() += 1;
                    } else if a.actor == cnv::ACTOR_CC_3 {
                        *report.slots.entry("cc 3".into()).or_default() += 1;
                    } else if a.actor == cnv::ACTOR_CC_4 {
                        *report.slots.entry("cc 4".into()).or_default() += 1;
                    } else if a.actor == cnv::ACTOR_SPEAKER {
                        *report.slots.entry("speaker".into()).or_default() += 1;
                    } else if a.actor == cnv::ACTOR_LISTENER {
                        *report.slots.entry("listener".into()).or_default() += 1;
                    } else if c.cast.iter().any(|(id, _)| *id == a.actor) {
                        *report.slots.entry("cast".into()).or_default() += 1;
                    } else {
                        *report.slots.entry("unresolved".into()).or_default() += 1;
                        *report.slot_ids.entry(a.actor).or_default() += 1;
                        *report.slot_kinds.entry(a.kind.to_string()).or_default() += 1;
                        report
                            .unresolved
                            .entry(a.actor)
                            .or_insert_with(|| name.to_string());
                    }
                    if a.kind == "Move Camera To Mark" {
                        sample(&mut report.move_args, a.arg);
                    } else if a.kind == "Set Camera" {
                        sample(&mut report.set_params, a.params);
                    }
                    if CAMERA_ACTIONS.contains(&a.kind) {
                        let shape = if a.arg.starts_with("auto.") {
                            format!("auto.{}", a.arg.strip_prefix("auto.").unwrap_or(""))
                        } else if a.arg.contains(':') {
                            "stage:mark".into()
                        } else if a.arg.is_empty() {
                            "(empty)".into()
                        } else {
                            format!("other: {}", a.arg)
                        };
                        *report.camera_args.entry(shape).or_default() += 1;
                    }
                    if RARE_ACTIONS.contains(&a.kind) {
                        let key = format!("{} | {}", a.arg, a.params);
                        *report
                            .rare_args
                            .entry((a.kind.to_string(), key))
                            .or_default() += 1;
                    }
                    match a.kind {
                        "Set Look At" => *report.look_at.entry(a.arg.to_string()).or_default() += 1,
                        "Hide Actor" => {
                            let key = format!("arg {:?} flag {:?}", a.arg, a.flag);
                            *report.hide.entry(key).or_default() += 1;
                        }
                        "Fade to Black" | "Fade from Black" => {
                            *report.fades.entry(a.arg.to_string()).or_default() += 1
                        }
                        "Play Music" => *report.music.entry(a.arg.to_string()).or_default() += 1,
                        "Set Posture" => *report.posture.entry(a.arg.to_string()).or_default() += 1,
                        "Snap To Posture" => {
                            *report.snap_posture.entry(a.arg.to_string()).or_default() += 1
                        }
                        "Equip Weapon" => {
                            let key =
                                format!("arg {:?} flag {:?} params {:?}", a.arg, a.flag, a.params);
                            *report.equip_weapon.entry(key).or_default() += 1;
                        }
                        "Hide Helmet" => {
                            let key =
                                format!("arg {:?} flag {:?} params {:?}", a.arg, a.flag, a.params);
                            *report.hide_helmet.entry(key).or_default() += 1;
                        }
                        "Play Animation" | "Queue Animation" => {
                            let stem = a.arg.rsplit('.').next().unwrap_or("").to_string();
                            *report.gesture_stems.entry(stem).or_default() += 1;
                            if param(a.params, "start").unwrap_or(0.0) > 0.05 {
                                report.late_gestures += 1;
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
        report.nodes_total += 1;
        let has_line = node_has_line(node);
        let has_next = matches!(get(node, cnv::NEXT), Some(Value::List(l)) if !l.is_empty());
        if track_count > 1 {
            report.multi_track += 1;
        }
        if track_count == 0 && has_line {
            report.line_without_timeline += 1;
            if !has_next {
                report.line_dead_ends += 1;
            }
        }
        if no_timelines && has_line {
            report.no_timeline_nodes += 1;
        }
        let has_speaker = get(node, cnv::SPEAKER).is_some();
        if !has_speaker && has_line {
            report.player_lines += 1;
        }
        if !has_speaker && !has_line && track_count > 0 {
            report.silent_beats += 1;
        }
        for action in cnv::camera_actions(node) {
            let shape = if action.seconds.is_some() {
                "move"
            } else {
                "set"
            };
            *report
                .node_camera
                .entry(format!("{shape} {:?}", action.mark))
                .or_default() += 1;
        }
    }
}

fn node_has_line(fields: &[Field]) -> bool {
    cnv::string_ref(fields).is_some()
}

/// Checks that need the decoded conversation and its stages.
fn conversation_checks(
    catalog: &PrototypeCatalog,
    install: &Install,
    cache: &mut HashMap<String, Option<stg::Stage>>,
    report: &mut Report,
    name: &str,
    c: &Conversation,
) {
    if c.root.is_empty() {
        report.rootless += 1;
    }
    if c.stages.len() > 1 {
        report.multi_stage += 1;
    }
    if c.stage.is_none() && c.stages.is_empty() {
        report.no_stage += 1;
    }
    if c.cast.iter().filter(|(_, f)| f.starts_with("npc.")).count() > 1 {
        report.multi_npc_cast += 1;
    }
    if c.nodes.iter().any(|n| n.listener.is_some()) {
        report.with_listener += 1;
    }
    // Node numbers that appear twice, across the main and special maps.
    let mut seen: HashSet<i64> = HashSet::new();
    for n in &c.nodes {
        if !seen.insert(n.id) {
            report.duplicate_nodes += 1;
        }
    }
    report.dangling += c.dangling().len();
    for n in &c.nodes {
        if let Some(speaker) = n.speaker
            && !c.cast.iter().any(|(id, _)| *id == speaker as i64)
        {
            report.unnamed_speaker += 1;
        }
    }
    if has_cycle(c) {
        report.cyclic += 1;
    }

    // Stages the conversation's own lists name, including stage groups.
    let mut listed: HashSet<String> = c.stages.clone().into_iter().collect();
    if let Some(s) = &c.stage {
        listed.insert(s.clone());
    }
    for g in &c.stage_groups {
        if let Some(p) = &g.player {
            listed.insert(p.stage.clone());
        }
        for (_, m) in &g.npcs {
            listed.insert(m.stage.clone());
        }
    }
    for s in &listed {
        check_stage(catalog, install, cache, report, s, None);
    }

    // Stage-group marks that are not on their stage.
    for g in &c.stage_groups {
        if let Some(p) = &g.player
            && let Some(stage) = stage_of(catalog, install, cache, &p.stage)
            && stage.actor(&p.mark).is_none()
        {
            *report
                .missing_group_marks
                .entry(format!("{}:{} (player)", p.stage, p.mark))
                .or_default() += 1;
        }
        for (_, m) in &g.npcs {
            if let Some(stage) = stage_of(catalog, install, cache, &m.stage)
                && stage.actor(&m.mark).is_none()
            {
                *report
                    .missing_group_marks
                    .entry(format!("{}:{} (npc)", m.stage, m.mark))
                    .or_default() += 1;
            }
        }
    }

    // Camera instructions in the timelines, against the stages the Director
    // loaded and the marks those stages hold.
    for n in &c.nodes {
        for track in &n.timelines {
            for kf in &track.keyframes {
                for a in &kf.actions {
                    if !CAMERA_ACTIONS.contains(&a.kind.as_str()) {
                        continue;
                    }
                    let Some((stage_name, mark)) = a.arg.split_once(':') else {
                        continue;
                    };
                    if !listed.iter().any(|s| s.eq_ignore_ascii_case(stage_name)) {
                        *report
                            .unlisted_camera_stages
                            .entry(format!("{name} -> {stage_name}"))
                            .or_default() += 1;
                    }
                    check_stage(
                        catalog,
                        install,
                        cache,
                        report,
                        stage_name,
                        Some((name, mark)),
                    );
                }
            }
        }
    }
}

/// A stage resolves and, when a mark is given, holds that mark.
fn check_stage(
    catalog: &PrototypeCatalog,
    install: &Install,
    cache: &mut HashMap<String, Option<stg::Stage>>,
    report: &mut Report,
    name: &str,
    mark: Option<(&str, &str)>,
) {
    if !cache.contains_key(name) {
        let stage = catalog_stage(catalog, install, name);
        if let Some(s) = &stage {
            report.stages_seen += 1;
            if !s.auto_cameras.is_empty() {
                report.stages_with_auto += 1;
            }
            for auto in &s.auto_cameras {
                *report
                    .auto_templates
                    .entry(auto.template.clone())
                    .or_default() += 1;
            }
        }
        cache.insert(name.to_string(), stage);
    }
    let Some(Some(stage)) = cache.get(name) else {
        *report.missing_stages.entry(name.to_string()).or_default() += 1;
        return;
    };
    if let Some((who, mark)) = mark
        && stage.camera(mark).is_none()
    {
        *report
            .missing_marks
            .entry(format!("{name}:{mark} (in {who})"))
            .or_default() += 1;
    }
}

/// A stage read by its exact name: `PrototypeCatalog::stage` also accepts a
/// part of a name, which would hide a wrong reference.
fn catalog_stage(catalog: &PrototypeCatalog, install: &Install, name: &str) -> Option<stg::Stage> {
    let fields = catalog.fields_by_name(install, name).ok()?;
    let stage = stg::read(&fields);
    (!stage.is_empty()).then_some(stage)
}

fn stage_of<'a>(
    catalog: &PrototypeCatalog,
    install: &Install,
    cache: &'a mut HashMap<String, Option<stg::Stage>>,
    name: &str,
) -> Option<&'a stg::Stage> {
    if !cache.contains_key(name) {
        let stage = catalog_stage(catalog, install, name);
        cache.insert(name.to_string(), stage);
    }
    cache.get(name)?.as_ref()
}

/// Whether any node leads back to itself, following `next` and link nodes.
fn has_cycle(c: &Conversation) -> bool {
    let mut state: HashMap<i64, u8> = HashMap::new();
    let mut stack: Vec<(i64, usize)> = vec![];
    for n in &c.nodes {
        if state.contains_key(&n.id) {
            continue;
        }
        stack.push((n.id, 0));
        while let Some((id, at)) = stack.pop() {
            let Some(node) = c.node(id) else { continue };
            if at == 0 {
                state.insert(id, 1);
            }
            let next = node.next.get(at).copied();
            match next {
                Some(to) => {
                    stack.push((id, at + 1));
                    match state.get(&to) {
                        Some(1) => return true,
                        Some(_) => {}
                        None => stack.push((to, 0)),
                    }
                }
                None => {
                    state.insert(id, 2);
                }
            }
        }
    }
    false
}

fn print(r: &Report, catalog: &PrototypeCatalog, install: &Install) {
    section("actions the Director does not handle");
    let mut unhandled = 0;
    for (kind, count) in &r.actions {
        if !HANDLED_ACTIONS.contains(&kind.as_str()) {
            unhandled += count;
            println!("  {count:7}  {kind}");
        }
    }
    println!("  ({unhandled} actions in total)");

    section("timeline action names, most used");
    let mut actions: Vec<_> = r.actions.iter().collect();
    actions.sort_by(|a, b| b.1.cmp(a.1));
    for (kind, count) in actions.iter().take(30) {
        let mark = if HANDLED_ACTIONS.contains(&kind.as_str()) {
            ""
        } else {
            "  <- not handled"
        };
        println!("  {count:7}  {kind}{mark}");
    }

    section("track conditions");
    for ((kind, arg), count) in &r.conditions {
        let mark = if HANDLED_CONDITIONS.contains(&kind.as_str()) {
            ""
        } else {
            "  <- treated as true"
        };
        println!("  {count:7}  {kind} {arg:?}{mark}");
    }

    section("condition-stream references");
    for (id, count) in &r.stream_refs {
        match CLASS_REFS.iter().find(|(r, _)| r == id) {
            Some((_, name)) => println!("  {count:7}  {id:016x}  {name}"),
            None => println!("  {count:7}  {id:016x}  <- no class mapping"),
        }
    }

    section("actor slots");
    for (slot, count) in &r.slots {
        println!("  {count:7}  {slot}");
    }
    show_examples(
        "unresolved slot ids",
        r.unresolved
            .iter()
            .map(|(id, name)| format!("{id} in {name}")),
    );

    section("camera instruction arguments");
    for (shape, count) in &r.camera_args {
        println!("  {count:7}  {shape}");
    }

    section("parameter keys by action");
    for ((kind, key), count) in &r.params {
        println!("  {count:7}  {kind}: {key}");
    }

    section("chestnuts");
    println!("  keyframe timestamp types: {:?}", r.kf_time);
    println!("  nodes with more than one track: {}", r.multi_track);
    println!("  empty tracks: {}", r.empty_tracks);
    println!("  non-track items in TIMELINES: {}", r.foreign_track_items);
    println!(
        "  lines with no timeline (never advance alone): {}",
        r.line_without_timeline
    );
    println!("  negative keyframe times: {}", r.negative_times);
    println!(
        "  stage groups missing a mark: {}",
        r.missing_group_marks.values().sum::<usize>()
    );
    show_examples(
        "  stage group marks not on the stage",
        r.missing_group_marks
            .iter()
            .map(|(k, v)| format!("{k} ({v})")),
    );
    println!(
        "  camera stages not in the conversation's stage lists: {}",
        r.unlisted_camera_stages.values().sum::<usize>()
    );
    show_examples(
        "  unlisted stage examples",
        r.unlisted_camera_stages
            .iter()
            .map(|(k, v)| format!("{k} ({v})")),
    );
    println!(
        "  stages that do not read: {}",
        r.missing_stages.values().sum::<usize>()
    );
    show_examples(
        "  missing stages",
        r.missing_stages.iter().map(|(k, v)| format!("{k} ({v})")),
    );
    println!(
        "  camera marks the stage lacks: {}",
        r.missing_marks.values().sum::<usize>()
    );
    show_examples(
        "  missing marks",
        r.missing_marks.iter().map(|(k, v)| format!("{k} ({v})")),
    );
    println!(
        "  conversations with more than one stage listed: {}",
        r.multi_stage
    );
    println!("  conversations with no stage: {}", r.no_stage);
    println!(
        "  stages read: {}, of them with auto templates: {}",
        r.stages_seen, r.stages_with_auto
    );
    show_examples(
        "  auto camera templates",
        r.auto_templates.iter().map(|(k, v)| format!("{k:?} ({v})")),
    );
    println!("  nodes walked: {}", r.nodes_total);
    println!(
        "  lines in nodes with no timeline field: {}",
        r.no_timeline_nodes
    );
    println!(
        "  lines whose node has nothing after it: {}",
        r.line_dead_ends
    );
    println!("  player lines (no speaker): {}", r.player_lines);
    println!("  silent beats with a timeline: {}", r.silent_beats);
    println!("  gestures that start inside the node: {}", r.late_gestures);
    println!("  conversations with a loop: {}", r.cyclic);
    println!("  conversations with no root: {}", r.rootless);
    println!("  duplicate node numbers: {}", r.duplicate_nodes);
    println!("  dangling links: {}", r.dangling);
    println!(
        "  nodes whose speaker is not in the cast: {}",
        r.unnamed_speaker
    );
    println!(
        "  conversations with more than one npc in the cast: {}",
        r.multi_npc_cast
    );
    println!("  conversations that set a listener: {}", r.with_listener);

    section("keyframes with no timestamp, by the first action on them");
    show(&r.absent_time, 20);
    section("node camera instructions (the fallback path)");
    show(&r.node_camera, 20);
    section("Set Camera parameters");
    show(&r.set_params, 30);
    section("Move Camera To Mark arguments");
    show(&r.move_args, 30);
    println!("rare action arguments:");
    for ((kind, arg), n) in &r.rare_args {
        println!("  {n:>5}  {kind}: {arg}");
    }
    section("actions whose actor slot the cast does not name");
    show(&r.slot_kinds, 20);
    section("actor slot ids the cast does not name");
    let mut slots: Vec<_> = r.slot_ids.iter().collect();
    slots.sort_by(|a, b| b.1.cmp(a.1));
    for (id, count) in slots.iter().take(20) {
        let name = catalog.name_by_id(install, **id as u64).unwrap_or_default();
        println!("  {count:10}  {id}  {name}");
    }
    println!("  {} distinct", r.slot_ids.len());
    section("Set Look At arguments");
    show(&r.look_at, 25);
    section("Hide Actor arguments");
    show(&r.hide, 25);
    section("fade arguments");
    show(&r.fades, 25);
    section("Set Posture arguments");
    show(&r.posture, 25);
    section("Snap To Posture arguments");
    show(&r.snap_posture, 25);
    section("Equip Weapon arguments");
    show(&r.equip_weapon, 25);
    section("Hide Helmet arguments");
    show(&r.hide_helmet, 25);
    section("Play Music cues (top)");
    show(&r.music, 25);
    println!("  {} distinct cues", r.music.len());
    section("gesture stems (top)");
    show(&r.gesture_stems, 40);
    println!("  {} distinct stems", r.gesture_stems.len());
}

/// One `key=value` from an action's semicolon-separated parameters.
fn param(params: &str, key: &str) -> Option<f32> {
    params.split(';').find_map(|part| {
        let (k, v) = part.split_once('=')?;
        k.trim()
            .eq_ignore_ascii_case(key)
            .then(|| v.trim().parse().ok())
            .flatten()
    })
}

/// Keeps one more example of `key`, up to a fixed number of distinct ones.
fn sample(map: &mut BTreeMap<String, usize>, key: &str) {
    const MOST: usize = 30;
    if let Some(count) = map.get_mut(key) {
        *count += 1;
    } else if map.len() < MOST {
        map.insert(key.to_string(), 1);
    }
}

fn section(title: &str) {
    println!("\n== {title} ==");
}

fn show(map: &BTreeMap<String, usize>, n: usize) {
    let mut items: Vec<_> = map.iter().collect();
    items.sort_by(|a, b| b.1.cmp(a.1));
    for (key, count) in items.iter().take(n) {
        println!("  {count:7}  {key}");
    }
}

fn show_examples(title: &str, items: impl Iterator<Item = String>) {
    let items: Vec<String> = items.take(EXAMPLES).collect();
    if items.is_empty() {
        return;
    }
    println!("{title}:");
    for item in items {
        println!("    {item}");
    }
}
