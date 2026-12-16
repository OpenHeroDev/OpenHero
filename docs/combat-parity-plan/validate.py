#!/usr/bin/env python3
"""Validate OpenHero/docs/combat-parity-plan/plan.json against plan.schema.json and audit invariants."""

import json
import re
import sys
from pathlib import Path

PLAN_DIR = Path(__file__).resolve().parent
OPENHERO_ROOT = PLAN_DIR.parent.parent
DOCS_DIR = OPENHERO_ROOT / "docs"
SCHEMA_PATH = PLAN_DIR / "plan.schema.json"
PLAN_PATH = PLAN_DIR / "plan.json"

AUDIT_FILES = [
    ("AE", "COMBAT-AUDIT-ABILITY-EXECUTION.md", (15, 11, 6)),
    ("SM", "COMBAT-AUDIT-STATS-AND-MATH.md", (17, 15, 12)),
    ("AC", "COMBAT-AUDIT-AURAS-AND-CC.md", (16, 10, 9)),
    ("CR", "COMBAT-AUDIT-CLASSES-AND-RESOURCES.md", (20, 8, 4)),
    ("AI", "COMBAT-AUDIT-AI-AND-THREAT.md", (29, 23, 11)),
    ("UI", "COMBAT-AUDIT-UI-ANIMATION-AUDIO.md", (13, 16, 5)),
]


def check_schema(plan: dict, schema: dict) -> list[str]:
    errors = []
    try:
        import jsonschema
        validator = jsonschema.Draft202012Validator(schema)
        for err in sorted(validator.iter_errors(plan), key=lambda e: list(e.path)):
            errors.append(f"Schema error at {'.'.join(str(p) for p in err.path)}: {err.message}")
    except ImportError:
        pass

    # Built-in strict structural validation (works with zero external packages)
    required_top = [
        "$schema", "schema_version", "generated_from", "scope",
        "summary", "phases", "work_packages", "findings", "excluded_findings",
    ]
    for k in required_top:
        if k not in plan:
            errors.append(f"Missing top-level key: {k}")

    if plan.get("$schema") != "./plan.schema.json":
        errors.append("Invalid $schema pointer")
    if plan.get("schema_version") != "1.0.0":
        errors.append("Invalid schema_version")

    wp_re = re.compile(r"^WP-[1-6]\.[1-9][0-9]*$")
    ph_re = re.compile(r"^P[1-6]$")
    fid_re = re.compile(r"^(AE|SM|AC|CR|AI|UI)-(D|M|U)[0-9]{2}$")
    file_re = re.compile(r"^crates/[a-z0-9_]+/.+\.rs$")

    for p in plan.get("phases", []):
        if not ph_re.match(p.get("id", "")):
            errors.append(f"Invalid phase id: {p.get('id')}")
        if ":" in p.get("title", ""):
            errors.append(f"Phase title contains colon: {p.get('title')}")

    for wp in plan.get("work_packages", []):
        if not wp_re.match(wp.get("id", "")):
            errors.append(f"Invalid work_package id: {wp.get('id')}")
        if ":" in wp.get("title", ""):
            errors.append(f"Work package title contains colon: {wp.get('title')}")
        if not wp.get("finding_ids"):
            errors.append(f"Work package {wp.get('id')} has empty finding_ids")
        for fp in wp.get("files", []):
            if not file_re.match(fp):
                errors.append(f"Invalid file path format in {wp.get('id')}: {fp}")

    for f in plan.get("findings", []):
        if not fid_re.match(f.get("id", "")):
            errors.append(f"Invalid finding id: {f.get('id')}")
        if not f.get("work_package_ids"):
            errors.append(f"Finding {f.get('id')} has empty work_package_ids")

    for ef in plan.get("excluded_findings", []):
        if not fid_re.match(ef.get("id", "")):
            errors.append(f"Invalid excluded_finding id: {ef.get('id')}")
        if ef.get("exclusion_reason") not in ("out_of_scope_space_combat", "out_of_scope_companions"):
            errors.append(f"Invalid exclusion_reason on {ef.get('id')}: {ef.get('exclusion_reason')}")

    return errors


def check_audit_completeness(plan: dict) -> list[str]:
    errors = []
    expected_ids = set()
    for prefix, fname, exp in AUDIT_FILES:
        lines = (DOCS_DIR / fname).read_text(encoding="utf-8").splitlines()
        sec = None
        cnt = {"D": 0, "M": 0, "U": 0}
        for raw in lines:
            s = raw.strip()
            if s.startswith("## "):
                if "Divergence" in s:
                    sec = "D"
                elif "Missing" in s:
                    sec = "M"
                elif "Open Uncertainties" in s:
                    sec = "U"
                else:
                    sec = None
            elif sec:
                is_item = False
                if s.startswith("| ") and not s.startswith("|---") and not s.startswith("| ---"):
                    col0 = s.strip("|").split("|")[0].strip()
                    if col0 not in ("Topic", "Area", "Subsystem Topic", "Subsystem", "Category", "Item"):
                        is_item = True
                elif re.match(r"^\d+\.\s+", s) or s.startswith("- "):
                    is_item = True
                if is_item:
                    cnt[sec] += 1
                    expected_ids.add(f"{prefix}-{sec}{cnt[sec]:02d}")
        if (cnt["D"], cnt["M"], cnt["U"]) != exp:
            errors.append(f"{fname} count mismatch: got {(cnt['D'], cnt['M'], cnt['U'])}, expected {exp}")

    in_ids = [f["id"] for f in plan["findings"]]
    ex_ids = [f["id"] for f in plan["excluded_findings"]]
    if len(in_ids) != len(set(in_ids)):
        errors.append("Duplicate IDs in findings")
    if len(ex_ids) != len(set(ex_ids)):
        errors.append("Duplicate IDs in excluded_findings")
    overlap = set(in_ids) & set(ex_ids)
    if overlap:
        errors.append(f"Overlap between findings and excluded_findings: {sorted(overlap)}")

    actual_all = set(in_ids) | set(ex_ids)
    missing = expected_ids - actual_all
    extra = actual_all - expected_ids
    if missing:
        errors.append(f"Missing audit findings: {sorted(missing)}")
    if extra:
        errors.append(f"Unexpected extra findings: {sorted(extra)}")
    return errors


def check_dag_and_links(plan: dict) -> list[str]:
    errors = []
    phase_ids = {p["id"] for p in plan["phases"]}
    wp_ids = {w["id"] for w in plan["work_packages"]}
    finding_ids = {f["id"] for f in plan["findings"]}
    excluded_ids = {f["id"] for f in plan["excluded_findings"]}

    # Phase DAG
    p_deps = {p["id"]: p["depends_on_phases"] for p in plan["phases"]}
    for pid, deps in p_deps.items():
        for d in deps:
            if d not in phase_ids:
                errors.append(f"Phase {pid} depends on unknown phase {d}")
    if has_cycle(p_deps):
        errors.append("Cycle detected in phases dependency graph")

    # Phase <-> WP linkage
    seen_wps_in_phases = set()
    for p in plan["phases"]:
        for wid in p["work_package_ids"]:
            if wid not in wp_ids:
                errors.append(f"Phase {p['id']} lists unknown work package {wid}")
            seen_wps_in_phases.add(wid)
    if seen_wps_in_phases != wp_ids:
        errors.append(f"Work packages not mapped to phases: {sorted(wp_ids - seen_wps_in_phases)}")

    # WP DAG
    w_deps = {w["id"]: w["depends_on"] for w in plan["work_packages"]}
    for wid, deps in w_deps.items():
        for d in deps:
            if d not in wp_ids:
                errors.append(f"Work package {wid} depends on unknown WP {d}")
    if has_cycle(w_deps):
        errors.append("Cycle detected in work_packages dependency graph")

    # Bidirectional WP <-> Finding linkage
    wp_to_f = {w["id"]: set(w["finding_ids"]) for w in plan["work_packages"]}
    f_to_wp = {f["id"]: set(f["work_package_ids"]) for f in plan["findings"]}

    for wid, fids in wp_to_f.items():
        for fid in fids:
            if fid in excluded_ids:
                errors.append(f"Work package {wid} references excluded finding {fid}")
            elif fid not in finding_ids:
                errors.append(f"Work package {wid} references unknown finding {fid}")
            elif wid not in f_to_wp[fid]:
                errors.append(f"Non-reciprocal link: {wid} -> {fid} missing in finding.work_package_ids")

    for fid, wids in f_to_wp.items():
        for wid in wids:
            if wid not in wp_to_f:
                errors.append(f"Finding {fid} references unknown WP {wid}")
            elif fid not in wp_to_f[wid]:
                errors.append(f"Non-reciprocal link: {fid} -> {wid} missing in wp.finding_ids")

    return errors


def has_cycle(adj: dict[str, list[str]]) -> bool:
    state: dict[str, int] = {}

    def visit(n: str) -> bool:
        st = state.get(n, 0)
        if st == 1:
            return True
        if st == 2:
            return False
        state[n] = 1
        for nxt in adj.get(n, []):
            if nxt in adj and visit(nxt):
                return True
        state[n] = 2
        return False

    return any(visit(k) for k in adj)


def check_files_exist(plan: dict) -> list[str]:
    errors = []
    checked = set()
    for wp in plan["work_packages"]:
        for fp in wp["files"]:
            if fp not in checked:
                checked.add(fp)
                if not (OPENHERO_ROOT / fp).is_file():
                    errors.append(f"Missing file on disk (from {wp['id']}): {fp}")
    for f in plan["findings"]:
        for fp in f["files"]:
            if fp not in checked:
                checked.add(fp)
                if not (OPENHERO_ROOT / fp).is_file():
                    errors.append(f"Missing file on disk (from {f['id']}): {fp}")
    return errors


def check_clean_room_and_scope(plan: dict) -> list[str]:
    errors = []
    # Clean-room scan on all files in combat-parity-plan/
    bad_patterns = [
        (r"\b0x14[0-9a-fA-F]{4,}\b", "virtual address 0x14..."),
        (r"\b0x7ff[0-9a-fA-F]{4,}\b", "virtual address 0x7ff..."),
        (r"\.\?AV[A-Za-z0-9_@]+", "mangled RTTI name"),
        (r"\bvtable\b", "vtable reference"),
    ]
    for path in sorted(PLAN_DIR.iterdir()):
        if path.is_file() and path.name != "validate.py":
            text = path.read_text(encoding="utf-8")
            for pat, desc in bad_patterns:
                if re.search(pat, text, re.IGNORECASE):
                    errors.append(f"Clean-room violation ({desc}) in {path.name}")

    # Scope scan: no space combat or companion titles in active work packages
    for wp in plan["work_packages"]:
        t = wp["title"].lower()
        if any(k in t for k in ("space combat", "starfighter", "companion", "vfx")):
            errors.append(f"Out-of-scope keyword in active work package {wp['id']}: {wp['title']}")

    # Verify summary counts match
    s = plan["summary"]
    expected_summary = {
        "phases": len(plan["phases"]),
        "work_packages": len(plan["work_packages"]),
        "findings_total": len(plan["findings"]) + len(plan["excluded_findings"]),
        "findings_in_scope": len(plan["findings"]),
        "findings_excluded": len(plan["excluded_findings"]),
        "divergences_in_scope": sum(1 for f in plan["findings"] if f["kind"] == "divergence"),
        "missing_features_in_scope": sum(1 for f in plan["findings"] if f["kind"] == "missing_feature"),
        "open_uncertainties_in_scope": sum(1 for f in plan["findings"] if f["kind"] == "open_uncertainty"),
        "blocked_by_ssd2": sum(1 for f in plan["findings"] if f["requires_ssd2"]),
    }
    if s != expected_summary:
        errors.append(f"Summary mismatch: got {s}, expected {expected_summary}")

    return errors


def main() -> int:
    schema = json.loads(SCHEMA_PATH.read_text(encoding="utf-8"))
    plan = json.loads(PLAN_PATH.read_text(encoding="utf-8"))

    checks = [
        ("1. Schema validation", check_schema(plan, schema)),
        ("2. Audit 240-finding completeness", check_audit_completeness(plan)),
        ("3. DAG & bidirectional link integrity", check_dag_and_links(plan)),
        ("4. Cited Rust file existence", check_files_exist(plan)),
        ("5. Clean-room, scope, and summary invariants", check_clean_room_and_scope(plan)),
    ]

    all_ok = True
    for name, errs in checks:
        if errs:
            all_ok = False
            print(f"[FAIL] {name} ({len(errs)} error(s))")
            for e in errs[:20]:
                print(f"  - {e}")
        else:
            print(f"[PASS] {name}")

    return 0 if all_ok else 1


if __name__ == "__main__":
    sys.exit(main())
