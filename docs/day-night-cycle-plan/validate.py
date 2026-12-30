#!/usr/bin/env python3
"""Checks plan.json against its schema, its own links, and the OpenHero code it names."""

import json
import re
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent


def cycles(graph):
    done, path = set(), set()

    def visit(node):
        if node in path:
            return True
        if node in done:
            return False
        path.add(node)
        found = any(visit(n) for n in graph.get(node, []))
        path.discard(node)
        done.add(node)
        return found

    return any(visit(n) for n in graph)


def check(plan, schema):
    errors = []
    try:
        import jsonschema

        for e in jsonschema.Draft202012Validator(schema).iter_errors(plan):
            errors.append(f"schema: {'.'.join(map(str, e.path))}: {e.message}")
    except ImportError:
        errors.append("schema: the Python package jsonschema is not installed")
    if errors:
        return errors

    phases = {p["id"]: p for p in plan["phases"]}
    works = {w["id"]: w for w in plan["work_packages"]}
    finds = {f["id"]: f for f in plan["findings"]}
    for name, got in (("phases", phases), ("work_packages", works), ("findings", finds)):
        if len(got) != len(plan[name]):
            errors.append(f"{name}: an id is used twice")
    if cycles({k: v["depends_on_phases"] for k, v in phases.items()}):
        errors.append("phases: the dependencies form a loop")
    if cycles({k: v["depends_on"] for k, v in works.items()}):
        errors.append("work packages: the dependencies form a loop")
    order = list(phases)
    for w in works.values():
        if w["id"] not in phases[w["phase_id"]]["work_package_ids"]:
            errors.append(f"{w['id']}: its phase does not list it")
        for d in w["depends_on"]:
            if d not in works:
                errors.append(f"{w['id']}: depends on unknown {d}")
            elif order.index(works[d]["phase_id"]) > order.index(w["phase_id"]):
                errors.append(f"{w['id']}: depends on {d} in a later phase")
        for f in w["finding_ids"]:
            if f not in finds or w["id"] not in finds[f]["work_package_ids"]:
                errors.append(f"{w['id']}: {f} does not link back")
        for path in w["files"]:
            if not (ROOT / path).exists():
                errors.append(f"{w['id']}: {path} does not exist")
        for path in w["new_files"]:
            if w["status"] == "planned" and (ROOT / path).exists():
                errors.append(f"{w['id']}: new file {path} already exists")
    for f in finds.values():
        if not f["work_package_ids"]:
            errors.append(f"{f['id']}: no work package handles it")
        for w in f["work_package_ids"]:
            if w not in works or f["id"] not in works[w]["finding_ids"]:
                errors.append(f"{f['id']}: {w} does not link back")
        for a in f["anchors"]:
            path = ROOT / a["file"]
            if not path.is_file():
                errors.append(f"{f['id']}: {a['file']} does not exist")
            elif not re.search(rf"\b{re.escape(a['symbol'])}\b", path.read_text(encoding="utf-8")):
                errors.append(f"{f['id']}: {a['symbol']} is not in {a['file']}")
    for item in plan["phases"] + plan["work_packages"] + plan["findings"]:
        if ":" in item["title"]:
            errors.append(f"{item['id']}: the title has a colon")

    census = {c["id"]: c for c in plan["area_census"]}
    listed = {
        line.split("\t")[0].strip()
        for line in (ROOT / "data/areas.txt").read_text(encoding="utf-8").splitlines()
        if "\t" in line and not line.startswith("#")
    }
    if set(census) != listed:
        errors.append(f"census: differs from data/areas.txt in {sorted(set(census) ^ listed)}")
    for c in census.values():
        if bool(c["sun_schemes"]) != (c["policy"] in ("cycle", "review", "fixed")):
            errors.append(f"census: {c['id']} has a policy that does not fit its schemes")
    for a in plan["test_matrix"]["areas"]:
        if a["id"] not in census:
            errors.append(f"test matrix: {a['id']} is not in the census")

    want = {
        "phases": len(phases),
        "work_packages": len(works),
        "findings": len(finds),
        "areas_listed": len(census),
        "areas_with_sun": sum(bool(c["sun_schemes"]) for c in census.values()),
        "sun_schemes": sum(len(c["sun_schemes"]) for c in census.values()),
    }
    for p in ("cycle", "review", "fixed", "none", "unreadable"):
        want[f"policy_{p}"] = sum(c["policy"] == p for c in census.values())
    if plan["summary"] != want:
        errors.append(f"summary: should be {want}")

    rows = plan["math_model"]["grade_by_sun_elevation"]
    if [r["elevation_deg"] for r in rows] != sorted((r["elevation_deg"] for r in rows), reverse=True):
        errors.append("grade: the rows are not in falling order")
    if rows[0] != {"elevation_deg": 20, "light": [1, 1, 1], "sky": [1, 1, 1], "fog": [1, 1, 1],
                   "sky_max": 1, "reflection": 1, "stars": 0}:
        errors.append("grade: the first row is not neutral at 20 degrees")
    return errors


def main():
    load = lambda name: json.loads((HERE / name).read_text(encoding="utf-8"))
    plan = load("plan.json")
    errors = check(plan, load("plan.schema.json"))
    for e in errors:
        print(f"FAIL {e}")
    if not errors:
        print(f"PASS {plan['summary']}")
    return 1 if errors else 0


if __name__ == "__main__":
    sys.exit(main())
