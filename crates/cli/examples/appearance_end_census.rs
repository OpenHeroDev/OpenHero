//! Counts how the client would end the effects each appearance script plays.
//!
//! An appearance ends right after its steps run, unless it waits on a caster
//! animation or a projectile. When it ends, an effect without a master
//! timeout is removed at once. This tool sorts every `epp.` script by what it
//! waits on, and counts the effects it plays by whether they have a master
//! timeout. Pass `--list` to print every script that waits on nothing and
//! plays an effect without a timeout.
//!
//! cargo run --release -p cli --example appearance_end_census [-- --list]

use fmt_swtor::gom::epp;
use std::collections::{BTreeMap, HashMap};

fn main() {
    let list = std::env::args().any(|a| a == "--list");
    let root = tor_vfs::Install::find().expect("no install");
    let install = tor_vfs::Install::open(&root).expect("open install");
    let catalog = swtor_world::catalog::PrototypeCatalog::with_abilities(&install);
    // `with_abilities` also indexes the `epp.` scripts abilities name.
    let names = catalog.names_starting_with("epp.");
    // Script name (lower case) -> the triggers that play it. An appearance
    // named outside any trigger is played when the ability activates.
    let source = swtor_world::catalog::InstallSource {
        catalog: &catalog,
        install: &install,
    };
    let mut script_triggers: HashMap<String, std::collections::BTreeSet<String>> = HashMap::new();
    let abilities = catalog.names_starting_with("abl.");
    let mut effect_records = 0usize;
    for an in &abilities {
        let Ok(f) = catalog.fields_by_name(&install, an) else {
            continue;
        };
        walk(&f.fields, "ability activation", &mut script_triggers);
        let numbers = fmt_swtor::gom::known::Ability::from_fields(&f);
        for id in numbers.effect_ids {
            use swtor_world::catalog::PrototypeSource;
            if let Ok(ef) = source.fields_by_id(id) {
                effect_records += 1;
                walk(
                    &ef.fields,
                    "effect, outside a trigger",
                    &mut script_triggers,
                );
            }
        }
    }
    println!(
        "{} ability records, {} effect records read, {} scripts named by them",
        abilities.len(),
        effect_records,
        script_triggers.len()
    );
    let mut by_trigger: BTreeMap<(String, &'static str), usize> = BTreeMap::new();
    // Effect name -> (resolved, has master timeout, master timer type).
    let mut fx_cache: HashMap<String, Option<(bool, String)>> = HashMap::new();
    let mut table: BTreeMap<(&'static str, &'static str), (usize, usize)> = BTreeMap::new();
    let mut scripts: BTreeMap<&'static str, usize> = BTreeMap::new();
    let mut listed = Vec::new();
    let mut handles: BTreeMap<(&'static str, &'static str), usize> = BTreeMap::new();
    let mut stop_handles: usize = 0;
    for name in &names {
        let Ok(fields) = catalog.fields_by_name(&install, name) else {
            continue;
        };
        let s = epp::read(&fields.fields);
        let caster_anim = s
            .actions
            .iter()
            .any(|a| a.who == epp::Who::Caster && !a.overlay);
        let projectile = s
            .effects
            .iter()
            .any(|e| e.projectile_speed.is_some() || e.projectile_constant_time.is_some());
        let wait = match (caster_anim, projectile) {
            (true, true) => "animation and projectile",
            (true, false) => "caster animation",
            (false, true) => "projectile",
            (false, false) => "nothing",
        };
        *scripts.entry(wait).or_default() += 1;
        let mut untimed_here = Vec::new();
        for e in &s.effects {
            if e.fx.is_empty() {
                continue;
            }
            let info = fx_cache
                .entry(e.fx.to_ascii_lowercase())
                .or_insert_with(|| {
                    swtor_combat_data::fx::resolve(&install, &e.fx, false)
                        .map(|r| (r.master_timeout > 0.0, format!("{:?}", r.master_timer_type)))
                })
                .clone();
            let kind = match &info {
                None => "effect not found",
                Some((true, _)) => "has master timeout",
                Some((false, t)) if t == "OneShot" => "no timeout, ONESHOT master",
                Some((false, _)) => "no timeout",
            };
            let row = table.entry((wait, kind)).or_default();
            row.0 += 1;
            if kind == "no timeout" || kind == "no timeout, ONESHOT master" {
                untimed_here.push(e.fx.clone());
            }
            if e.is_looping {
                row.1 += 1;
            }
            if (kind == "no timeout" || kind == "no timeout, ONESHOT master") && wait == "nothing" {
                let h = if e.handle.as_deref().is_some_and(|h| !h.is_empty()) {
                    "with handle"
                } else {
                    "no handle"
                };
                let l = if e.is_looping {
                    "looping"
                } else {
                    "not looping"
                };
                *handles.entry((h, l)).or_default() += 1;
                let trig = match script_triggers.get(&name.to_ascii_lowercase()) {
                    None => "not named by any ability or effect".to_string(),
                    Some(t) => t.iter().cloned().collect::<Vec<_>>().join(" + "),
                };
                *by_trigger.entry((trig, l)).or_default() += 1;
            }
        }
        stop_handles += s.stop_effects.len();
        if wait == "nothing" && !untimed_here.is_empty() {
            listed.push((name.clone(), untimed_here));
        }
    }
    println!(
        "{} appearance scripts, {} distinct effects",
        names.len(),
        fx_cache.len()
    );
    println!("\nScripts by what they wait on:");
    for (k, n) in &scripts {
        println!("  {n:6}  {k}");
    }
    println!(
        "\nEffect plays by what the script waits on and the effect's master timeout (plays, of which looping):"
    );
    for ((w, k), (n, l)) in &table {
        println!("  {n:6} {l:6}  {w:26} {k}");
    }
    println!("\nUntimed effects in scripts that wait on nothing, by handle and looping:");
    for ((h, l), n) in &handles {
        println!("  {n:6}  {h}, {l}");
    }
    println!("{stop_handles} StopFX commands in all scripts");
    println!("\nThe same untimed effects, by the triggers that play their script:");
    let mut rows: Vec<_> = by_trigger.iter().collect();
    rows.sort_by(|a, b| b.1.cmp(a.1));
    for ((t, l), n) in rows {
        println!("  {n:6}  {l:12} {t}");
    }
    println!(
        "\n{} scripts wait on nothing and play at least one effect without a master timeout.",
        listed.len()
    );
    if list {
        for (n, fx) in &listed {
            println!("  {n}: {}", fx.join(", "));
        }
    }
}

const TRIGGER_NAME: u64 = 0x4000_0004_e251_d1ce; // effTriggerName
const TRIGGERS_LIST: u64 = 0x4000_0004_e251_d1c3; // effTriggers
const EPP_SPEC: u64 = 0x4000_0002_f5e6_dc5a; // effSubEffectEppSpec
const EPP_ON_APPLY: u64 = 0x4000_0008_9daa_9ff6; // effSubEffectEppOnApply
const TRIGGERS: [&str; 46] = [
    "",
    "Invalid",
    "OnTick",
    "OnTravelComplete",
    "OnDamageTaken",
    "OnPreRemove",
    "OnTimerExpired",
    "OnApply",
    "OnEffectReceived",
    "OnChannelingEnded",
    "OnDamageDealt",
    "OnWeaponModeChanged",
    "OnPreDamageTaken",
    "OnDeath",
    "OnChargesIncreased",
    "OnConversationEntered",
    "OnChargesDecreased",
    "OnEffectApplied",
    "OnEffectDispelled",
    "OnProjectileHit",
    "OnAuraEntered",
    "OnAuraExited",
    "OnConversationExited",
    "OnMove",
    "OnAvoid",
    "OnKill",
    "OnPreDamageDealt",
    "OnFlurryBegin",
    "OnMoveStop",
    "OnRemove",
    "OnRefresh",
    "OnPreDeath",
    "OnHealingDealt",
    "OnHealingTaken",
    "OnPreHealingDealt",
    "OnPreHealingTaken",
    "OnStunned",
    "OnStunRemoved",
    "OnReplayLoopingEpp",
    "OnAbilityActivate",
    "OnAbilityPostActivate",
    "OnEnterCombat",
    "OnExitCombat",
    "trigger 43",
    "trigger 44",
    "trigger 45",
];

/// Notes every `epp.` script name under `fields`, with the trigger of the
/// nearest object above it that names one.
fn walk(
    fields: &[fmt_swtor::gom::fields::Field],
    trigger: &str,
    out: &mut HashMap<String, std::collections::BTreeSet<String>>,
) {
    use fmt_swtor::gom::fields::Value;
    let mut here = trigger.to_string();
    // A sub-effect's `effTriggers` list names when its own actions run.
    for f in fields {
        if f.id == TRIGGERS_LIST
            && let Value::List(l) = &f.value
        {
            let mut names = Vec::new();
            for t in l {
                if let Value::Object(o) = t {
                    for g in o {
                        if g.id == TRIGGER_NAME
                            && let Value::Enum(x) | Value::Int(x) = g.value
                        {
                            names.push(
                                TRIGGERS
                                    .get(x as usize)
                                    .map(|s| s.to_string())
                                    .unwrap_or_else(|| format!("trigger {x}")),
                            );
                        }
                    }
                }
            }
            if !names.is_empty() {
                here = format!("sub-effect on {}", names.join("/"));
            }
        }
    }
    // An `effSubEffectEppDetails` entry: a script and its `OnApply` flag.
    let spec = fields.iter().find_map(|f| match (&f.value, f.id) {
        (Value::Str(s), EPP_SPEC) => Some(s.clone()),
        _ => None,
    });
    if let Some(spec) = spec {
        let on_apply = fields
            .iter()
            .any(|f| f.id == EPP_ON_APPLY && f.value == Value::Bool(true));
        let label = if on_apply {
            "appearance list, OnApply"
        } else {
            "appearance list, not OnApply"
        };
        out.entry(spec.to_ascii_lowercase())
            .or_default()
            .insert(label.to_string());
        return;
    }
    fn value(v: &Value, t: &str, out: &mut HashMap<String, std::collections::BTreeSet<String>>) {
        match v {
            Value::Str(s) if s.starts_with("epp.") => {
                out.entry(s.to_ascii_lowercase())
                    .or_default()
                    .insert(t.to_string());
            }
            Value::List(l) => l.iter().for_each(|x| value(x, t, out)),
            Value::Map(m) => m.iter().for_each(|(k, x)| {
                value(k, t, out);
                value(x, t, out)
            }),
            Value::Object(o) => walk(o, t, out),
            _ => {}
        }
    }
    for f in fields {
        value(&f.value, &here, out);
    }
}
