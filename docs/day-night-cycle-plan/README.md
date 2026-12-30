# Day and Night Cycle Plan

This folder holds the plan for an optional day and night cycle in OpenHero. Nothing in it has been built yet.

- `plan.json` is the plan. It holds the player's options, the sun and colour maths, the findings in the current code, the work packages in order, the tests, the risks and the open questions. It also lists all 282 areas from `data/areas.txt` with the outdoor lighting schemes and the proposed policy of each.
- `plan.schema.json` describes the format of `plan.json`.
- `validate.py` checks the format, the links between items, and that every file and symbol the findings name exists in the code. Run it with `python3 docs/day-night-cycle-plan/validate.py`.

A work package starts as `planned` and moves to `in_progress`, `implemented` and `verified`. A package that is given up is `dropped`. Start a package only when everything in its `depends_on` list is `implemented` or `verified`.

An area's policy decides whether the cycle runs there.

| Policy | Meaning |
|---|---|
| `cycle` | The cycle runs in this area. |
| `review` | The area keeps its original hour until someone has looked at it. |
| `fixed` | The area has a sun but always keeps its original hour. |
| `none` | The area has no outdoor sun. |
| `unreadable` | The installed game does not hold this area. |
