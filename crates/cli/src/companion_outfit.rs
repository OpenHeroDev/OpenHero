//! `tor companion --outfit <spec>`: prints a companion's `_Equipment_Container`
//! name, slot count, each slot, equipped item, and whether appearance resolved.

use swtor_story::companion_gear::appearance_for_companion;
use swtor_story::companion_gear::{
    EquipmentContainer, EquippedSlotReport, read_companion_gear_info, read_equipment_container,
};
use swtor_story::companions::{Companion, Roster, read as read_roster};
use swtor_world::catalog::PrototypeCatalog;
use tor_vfs::Install;

use crate::json;

/// Resolves a companion `spec` argument (hex/decimal spec id, `npc.*` record
/// name, short name, or display name) against the roster.
fn resolve_companion<'a>(roster: &'a Roster, spec: &str) -> Option<&'a Companion> {
    let trimmed = spec.trim();
    let parsed_id = trimmed
        .strip_prefix("0x")
        .or_else(|| trimmed.strip_prefix("0X"))
        .and_then(|hex| u64::from_str_radix(hex, 16).ok())
        .or_else(|| trimmed.parse::<u64>().ok());
    if let Some(id) = parsed_id
        && let Some(c) = roster.companions.iter().find(|c| c.spec == id)
    {
        return Some(c);
    }
    roster
        .companions
        .iter()
        .find(|c| c.record.eq_ignore_ascii_case(trimmed))
        .or_else(|| {
            roster.companions.iter().find(|c| {
                c.short
                    .as_deref()
                    .is_some_and(|s| s.eq_ignore_ascii_case(trimmed))
            })
        })
        .or_else(|| roster.by_name(trimmed))
}

fn parse_equip_pairs(
    install: &Install,
    catalog: &PrototypeCatalog,
    container: &EquipmentContainer,
    equip: &[String],
) -> Result<Vec<(usize, u64)>, String> {
    let mut out = Vec::new();
    for entry in equip {
        let Some((slot_key, item_key)) = entry.split_once('=') else {
            return Err(format!("invalid --equip '{entry}', expected <slot>=<item>"));
        };
        let slot_key = slot_key.trim();
        let item_key = item_key.trim();

        let slot_idx = if let Ok(idx) = slot_key.parse::<usize>() {
            container
                .slot_by_index(idx)
                .map(|s| s.index)
                .ok_or_else(|| format!("slot index {idx} not in {}", container.name))?
        } else {
            container
                .slot_by_name(slot_key)
                .map(|s| s.index)
                .ok_or_else(|| format!("slot '{slot_key}' not in {}", container.name))?
        };

        let item_id = item_key
            .strip_prefix("0x")
            .or_else(|| item_key.strip_prefix("0X"))
            .and_then(|hex| u64::from_str_radix(hex, 16).ok())
            .or_else(|| item_key.parse::<u64>().ok())
            .or_else(|| catalog.id_by_name(install, item_key))
            .ok_or_else(|| format!("item '{item_key}' not found in catalog"))?;

        out.push((slot_idx, item_id));
    }
    Ok(out)
}

/// Runs `tor companion --outfit <spec>`, printing the companion's equipment
/// container name, slot count, each slot, equipped item, and whether each
/// item's appearance resolved.
pub fn run_outfit(install: &Install, spec: &str, equip: &[String], language: &str, as_json: bool) {
    let catalog = PrototypeCatalog::new(install);
    let roster = read_roster(install, &catalog, language);
    for warning in &roster.warnings {
        eprintln!("warning: {warning}");
    }

    let Some(companion) = resolve_companion(&roster, spec) else {
        eprintln!("companion '{spec}' not found");
        std::process::exit(1);
    };

    let gear_info = match read_companion_gear_info(install, &catalog, companion.spec) {
        Ok(info) => info,
        Err(e) => {
            eprintln!("{}: {e}", companion.record);
            std::process::exit(1);
        }
    };

    let Some(container_id) = gear_info.equipment_container_id else {
        eprintln!(
            "{}: companion has no _Equipment_Container",
            companion.record
        );
        std::process::exit(1);
    };

    let container = match read_equipment_container(install, &catalog, container_id) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("{}: {e}", companion.record);
            std::process::exit(1);
        }
    };

    let equipped = match parse_equip_pairs(install, &catalog, &container, equip) {
        Ok(e) => e,
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(1);
        }
    };

    let (appearance, reports) = match appearance_for_companion(
        install,
        &catalog,
        &companion.record,
        Some(&container),
        &equipped,
        gear_info.appearance_class,
        false,
    ) {
        Ok(res) => res,
        Err(e) => {
            eprintln!("{}: {e}", companion.record);
            std::process::exit(1);
        }
    };

    let reports = if reports.is_empty() {
        container
            .slots
            .iter()
            .map(|s| EquippedSlotReport {
                index: s.index,
                slot_name: s.name.clone(),
                appearance_slot: EquipmentContainer::appearance_slot_name(&s.name),
                item_id: None,
                item_record: None,
                ipp_record: None,
                appearance_resolved: false,
            })
            .collect()
    } else {
        reports
    };

    if as_json {
        println!(
            "{}",
            json_report(
                companion,
                gear_info.block_gear_reclaim,
                &container,
                &reports,
                &appearance.body_type,
                appearance.slots.len(),
            )
        );
    } else {
        print!(
            "{}",
            text_report(
                companion,
                gear_info.block_gear_reclaim,
                &container,
                &reports,
                &appearance.body_type,
                appearance.slots.len(),
            )
        );
    }
}

fn text_report(
    companion: &Companion,
    block_gear_reclaim: bool,
    container: &EquipmentContainer,
    reports: &[EquippedSlotReport],
    body_type: &str,
    appearance_slots: usize,
) -> String {
    let mut out = format!(
        "{} (spec {:016x}, body {}, {} base/layered appearance slots, block_gear_reclaim={})\n",
        companion.record, companion.spec, body_type, appearance_slots, block_gear_reclaim
    );
    out.push_str(&format!(
        "container: {} ({} slots)\n",
        container.name, container.slot_count
    ));
    for r in reports {
        let item_label = match (r.item_record.as_deref(), r.item_id) {
            (Some(name), _) => name.to_string(),
            (None, Some(id)) => format!("{id:#018x}"),
            (None, None) => "(empty)".to_string(),
        };
        let status = if r.item_id.is_none() {
            "base".to_string()
        } else if r.appearance_resolved {
            match r.ipp_record.as_deref() {
                Some(ipp) => format!("resolved ({ipp})"),
                None => "resolved".to_string(),
            }
        } else {
            "unresolved".to_string()
        };
        out.push_str(&format!(
            "  [{:>2}] {:<18} {:<36} {}\n",
            r.index, r.slot_name, item_label, status
        ));
    }
    out
}

fn json_report(
    companion: &Companion,
    block_gear_reclaim: bool,
    container: &EquipmentContainer,
    reports: &[EquippedSlotReport],
    body_type: &str,
    appearance_slots: usize,
) -> String {
    let slots: Vec<String> = reports
        .iter()
        .map(|r| {
            format!(
                "{{\"index\":{},\"slot\":{},\"appearance_slot\":{},\"item_id\":{},\"item_record\":{},\"ipp_record\":{},\"appearance_resolved\":{}}}",
                r.index,
                json::str(&r.slot_name),
                r.appearance_slot
                    .map_or_else(|| "null".to_string(), json::str),
                r.item_id
                    .map_or_else(|| "null".to_string(), |id| format!("\"{id:016x}\"")),
                r.item_record
                    .as_deref()
                    .map_or_else(|| "null".to_string(), json::str),
                r.ipp_record
                    .as_deref()
                    .map_or_else(|| "null".to_string(), json::str),
                r.appearance_resolved,
            )
        })
        .collect();
    format!(
        "{{\"spec\":\"{:016x}\",\"record\":{},\"body_type\":{},\"appearance_slots\":{},\"block_gear_reclaim\":{},\"container\":{},\"slot_count\":{},\"slots\":[{}]}}",
        companion.spec,
        json::str(&companion.record),
        json::str(body_type),
        appearance_slots,
        block_gear_reclaim,
        json::str(&container.name),
        container.slot_count,
        slots.join(",")
    )
}
