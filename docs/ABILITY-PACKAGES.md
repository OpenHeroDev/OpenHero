# Reading ability packages

How the class, advanced class, discipline and unlock level of every ability
were read from the install, so a reader built later starts from the same
facts instead of rediscovering them. The worked example is
`crates/swtor_world/examples/ability_map.rs`. `swtor_combat_data::loadout` reads the
same package map for kits and is the reader to extend rather than replace.

## 1. What the install holds

Abilities and their grouping live in the system-generated GOM data, not in a
database table or a text file. Around 726,000 named objects sit in 997 buckets
and 10,752 prototype files. Roughly 144,000 of them are `abl.*` ability
records. The grouping records are the ability packages, `apc.*`: 1,749 of them
exist, and 1,570 carry at least one entry of the ability map this document is
about.

An ability record does not name its class. Everything about ownership is on the
package:

| package | who gets it |
|---|---|
| `apc.<class>.base` | the base class, before an advanced class is chosen |
| `apc.<class>.<advanced>.base` | one advanced class |
| `apc.<class>.<advanced>.utility` | the advanced class's utility pool |
| `apc.<class>.<advanced>.<discipline>` | one discipline |
| `apc.<class>.<advanced>.<discipline>_mods` | the discipline's path tiers |

`apc.pc_default` is the set every player character carries. `apc.racials.<species>`
holds a species' social ability only. NPC kits are `apn.*` packages, reached
from an NPC's `npcClassPackage` and then `chrAbilityPackage`, which is what
`swtor_combat_data::loadout` already does.

The class names inside these package names are internal. `jedi_wizard` is the
Jedi Consular, `sith_sorcerer` is the Sith Inquisitor, `spy` is the Imperial
Agent, and the Trooper's Vanguard is `specialist`. The advanced classes keep
their own names: `force_wizard` is the Sage.

## 2. Read it through the object index, never by sweeping

The install's object index is two files in `swtor_main_global_1.tor`, starting
`PINF` and `PBCK`. `PINF` names every object and whether it is a prototype.
`PBCK` names every bucket file. `fmt_swtor::gom::pack` reads both
(`objects`, `buckets`, `prototype_path`, `bucket_path`), and the CLI's
`gom_sources` is the same code.

Read those 11,749 files and decode each `PROT` or `PBUK` node. The example does
this in about three seconds, and about six seconds including the string table.

Do not loop over `install.sweep_order()` and `read_hash` every entry. That
opens all 812,754 entries and needs random access over the whole 62 GB. A run
written that way was still going after four minutes with 21 GB resident when it
was stopped. On this machine that is the unbounded case the project's rules
warn about.

Both storage kinds hold packages and abilities, so handle `PROT` (one node per
file) and `PBUK` (a list of nodes per file). `node.kind()` returns only the text
before the first dot, so `class.pc.jedi_knight` reports `class`; match package
records by name prefix instead.

## 3. The package map

`ablPackageAbilitiesList` (`0x4000_0009_f478_7f5b`) is a map on each package.
The key is an ability's object id, as a reference. The value is an embedded
object of eight to ten fields. The client names every one of them, and the
names are in the margin below.

### The names come from the client's own field table

The GOM schema is named in the client's `gom.js`. `lgdolman/swtor-dx12-emu`
generates `src/main/kotlin/swtoremu/generated/cache/GomFields.kt` from it, and
that file holds 11,911 `put(<decimal id>, "<name>")` lines. Grep an id there
and the field's own name comes out, which is how every row below was settled:

```
curl -sfL -o /tmp/gomfields.kt \
  https://gitlab.com/lgdolman/swtor-dx12-emu/-/raw/main/src/main/kotlin/swtoremu/generated/cache/GomFields.kt
python3 -c 'print(0x4000_0002_eeb6_a660)'   # the file stores decimal ids
# 4611686031022270048
grep 4611686031022270048 /tmp/gomfields.kt
```

Use this table for any id whose meaning is a guess. It is the cheapest step in
this document by a wide margin, and `docs/REFERENCES.md` now says so.

| name | id | type | what the data shows |
|---|---|---|---|
| `ablAbilityDataRequiredLevel` | `0x4000_0002_eeb6_a65c` | Int | the level the package learns it at; `-1` when the package sets none |
| `ablAbilityDataRequiredToughness` | `0x4000_0002_eeb6_a65e` | Int | declared in the schema, absent from the class packages read |
| `ablAbilityDataAIChanceToUse` | `0x4000_0002_eeb6_a65f` | Int | an NPC's use weight; `-1` when unset; 1 to 250 occur |
| `ablAbilityDataAIHealthThreshold` | `0x4000_0002_eeb6_a660` | Int | a health percent, 1 to 100; `-1` when unset |
| `ablAbilityDataRanks` | `0x4000_0003_8b8e_a0df` | List of Int | the levels the rank table covers |
| `ablAbilityDataPackage` | `0x4000_0009_f478_7f5e` | Ref | the package that holds the entry |
| `ablAbilityDataSpec` | `0x4000_0009_f478_7f5f` | Ref | the ability record, the same id as the key in all 33,703 entries |
| `ablAbilityDataActiveDuringAttackWaves` | `0x4000_000d_5c7a_4baf` | List of Int | `[0]` on player entries; higher values on NPC kits |
| `ablAbilityDataTemporaryQuickbarPosition` | `0x4000_004e_55d7_6728` | List of Int | empty on player entries; 1 to 8 on some NPC kits |
| `ablAbilityDataAutoAcquire` | `0x4000_0003_c502_92db` | Bool | written true or not written; never false |
| `ablAbilityDataAutoAcquireLearnPath` | `0x4000_004e_142d_b5e8` | Bool | written true or not written; never false |

`swtor_combat_data::loadout` already reads three of these ids under its own names
(`ENTRY_LEVEL`, `ENTRY_CHANCE`, `ENTRY_PRIORITY`), so a reader built from this
document and that module agree on the numbers.

### The two acquirement flags

Both bools are written only when true. A missing field reads as false, and that
is how the first pass miscounted the learn-path flag as "false on 995 entries".
They split the data cleanly, which is the best evidence for what they mean:

| package kind | neither | `AutoAcquire` | `AutoAcquireLearnPath` | both |
|---|---|---|---|---|
| class base | 6 | 36 | 73 | 32 |
| advanced class base | 0 | 89 | 0 | 388 |
| discipline | 2 | 0 | 626 | 0 |
| utility pool | 0 | 0 | 152 | 0 |
| discipline path tiers | 862 | 0 | 42 | 0 |
| NPC kit (`apn.*`) | 24,746 | 0 | 0 | 0 |
| tutorial | 0 | 1,565 | 0 | 0 |
| companion | 18 | 1,909 | 0 | 0 |

The learn path flag marks what a player learns by levelling: every discipline
grant, every utility, and the advanced class's base package. `AutoAcquire`
marks what a package hands over whole, which is what a tutorial character, a
companion and an advanced class base package are. Neither is ever set on an
NPC kit.

The flags also say which entry of a duplicated ability is the live one. Saber
Ward is listed at level 7 in `apc.jedi_knight.base` with neither flag, and at
level 15 in the Guardian and Sentinel packages with both. The current (7.0)
ability lists put it at 15, so the level 7 row is a leftover from the old
levelling curve and the level 15 row is the grant. Shii-Cho Form repeats the
pattern, at level 2 unmarked and level 1 in both advanced class packages with
the learn path flag. The same holds for Combat Focus, listed at 1 in the Knight
package with no flag and at 15 in each Guardian discipline with the learn path
one. A reader that wants one level per ability should prefer the flagged entry
and treat an unflagged duplicate as history.

### The AI health threshold

The threshold is a percentage, and the abilities that carry one sort by role:

- defensive and healing entries sit low: 10 for a boss's enrage, 25 to 35 for
  a tank's cooldown, 50 for Saber Ward, 50 to 80 for NPC heals;
- attacks sit high: 85 to 99 for a boss's shots and grenades;
- player entries that carry one read the same way, 90 for Seethe and 50 for
  Saber Ward.

That reads as "use the ability when health is at or below this percentage",
but the direction is an inference. The field name gives the threshold, not the
comparison. The chance field is the one that decides whether the NPC tries it
at all, and its values above 100 (200 and 250 occur) show it is a weight rather
than a probability.

### Ranks

The ranks list is the run of levels the ability's rank table covers. For most
class abilities it is every level from the grant level to 80, 73 entries for a
level 8 ability. Some entries carry a single level, and Speeder Piloting in
`apc.pc_default` carries `[10, 20, 35]`, its three ranks. On the general
actions the list reads `[0]`, meaning no rank scaling.

Treat the grant level as the fact, and the rank list as the levels the numbers
are looked up at. The name says rank, so it is not the same question as "when
does the player learn this".

## 4. Reading a grant level without writing a decoder

Two CLI commands show a package's raw fields, which is how the ids above were
settled:

```
tor gom apc.jedi_knight.guardian.defense --show apc.jedi_knight.guardian.defense
GOM_DEPTH=10 GOM_ITEMS=60 tor gom abl.agent.escape --show abl.agent.escape
```

`tor ability <name>` cannot be used for a package: its catalog indexes `abl`
and `epp` names only, so an `apc.*` name answers "no object named". Use
`tor gom` for packages and `tor ability` for ability records.

`GOM_DEPTH` and `GOM_ITEMS` control how much of a nested value prints. A map's
embedded objects are cut off at the default depth, which hides the string and
level fields.

## 5. The ability's name

An ability record carries `0x4000_0013_a787_ee87`, a map of string references.
Each value is an object holding `0x4000_0011_5ce8_7488` (Int, the string id)
and `0x4000_0011_5ce8_7489` (Str, the table name, `str.abl`).

Two traps here cost time:

- The map's key is not the string id. The inner `Int` is. A lookup by the key
  picks whichever variant its low half names, and for Escape that is 257, the
  message shown when the ability cannot be used, not the ability's name.
- A string id's high 32 bits name the string and its low 32 bits select a
  variant. `fmt_swtor::stb::lookup` returns every variant, exact match first,
  so ask for variant 0 explicitly. In the ability table variant 0 is the name,
  1 the description, 257 a message shown when the ability cannot be used, and
  314 is empty.

The table is `fmt_swtor::stb::path("en-us", "abl")`, which is
`/resources/en-us/str/abl.stb`. `stb::read` borrows the bytes it is given, so a
helper that returns entries must keep the bytes alive; the example leaks one
copy because it is a one-shot report.

Check a lookup with the CLI instead of guessing:

```
tor str str.abl#814806835659009
```

It prints each variant with its low half in brackets.

## 6. What the level is not

An ability record's name carries a `/level/rank` suffix, for example
`abl.jedi_knight.force_leap/17/0`. That number is not the grant level. Force
Leap is granted at 1 by `apc.jedi_knight.base` and its records are `/17/*`. The
suffix is the level the standard damage and healing tables are read at
(`swtor_combat_data::combat::ability_level`), and the two numbers differ for most
abilities.

An ability usually has several rank records under the same name with different
second numbers (`/24/0` through `/24/7`). The package lists the ability once.

## 7. Checks made against the real install

- 1,749 `apc` records exist and 1,570 of them carry at least one entry, 8,957
  entries in all.
- The 136 player class packages hold 2,308 entries. None has a negative level
  and none has a ranks list starting below its grant level.
- Both acquirement bools are absent from all 24,746 NPC kit entries and both
  are never written false anywhere.
- Every one of the 48 disciplines has at least one granted ability.
- Grant levels in discipline packages fall at 1, 4, 5, 7, 10, 12, 13, 15, 17,
  19, 23, 25, 27, 31, 32, 35, 37, 39, 40, 43, 47, 50, 51, 56, 60, 64, 67, 68,
  73 and 78. The base class packages fill 1 to 9 first.
- Ten player entries have no English name: the eight faction proficiencies
  (one per base class) and two `_proc` abilities.
- Blade Storm reads at level 6, which the current wiki entry states. Guides
  written before the level curve changed put it at 7 and Force Sweep at 4, so an
  older guide is not a check on these numbers.
- Two class base entries are older than a marked duplicate and carry no flag:
  Shii-Cho Form at 2 against 1, and Saber Ward at 7 against 15. The report
  lists the marked level for both.

## 8. A reader in the engine

`loadout.rs` now carries every number an entry holds: the grant level, the NPC
priority and chance, the AI health threshold, the ranks list and both
acquirement flags. `loadout::merged` takes several packages and keeps one entry
per ability, preferring a marked entry over an unmarked duplicate and the first
marked entry over a later one. `read_packages` reads a class's packages through
it. The viewer reads the class's shared package, its advanced class package and
the discipline the options screen picked, so a Guardian's Defense bar holds
Guardian Slash and Warding Strike where its Focus bar holds Focused Burst.

In the sim an enemy waits on an entry's health threshold before using the
ability, at or below the percentage. The direction is the inference recorded
below, not an observed rule.

The steps for a new reader are:

1. Pick the packages for the character: `apc.<class>.base`,
   `apc.<class>.<advanced>.base`, `apc.<class>.<advanced>.<discipline>`, and
   optionally that discipline's `_mods` for its path tiers.
2. Keep the entries whose grant level is at or below the character's level.
   When two packages list the same ability at different levels, keep the entry
   that carries `AutoAcquireLearnPath` or `AutoAcquire`; an unflagged duplicate
   is history from an older levelling curve.
3. Resolve each ability record once, through `PrototypeCatalog` or the object
   index, and cache it by id. Two packages can name the same ability, so
   deduplicate by id.
4. Use `apc.pc_default` for the general actions (Sprint, Quick Travel, Speeder
   Piloting at 10, Emergency Fleet Pass at 10, Heroic Moment at 15) and
   `apc.racials.<species>` for the species social ability.

`apc.<class>.<advanced>.utility` lists the pool at level 1. The tier each
utility is offered at comes from the `_mods` packages, which list the utility
abilities at their tier level. One discipline's path package is named
`medicine_mods` rather than `medic_mods`; it is the only exception.

## 9. Still unknown

- Whether the AI health threshold means at or below the percentage. The name
  gives the threshold, not the comparison, and the direction is read from which
  kind of ability carries which number. The sim uses at or below, so a wrong
  direction shows as a defensive ability that waits too long or attacks that
  wait for damage.
- What `ablAbilityDataActiveDuringAttackWaves` and
  `ablAbilityDataTemporaryQuickbarPosition` are used for. The first is `[0]` on
  every player entry and holds higher numbers on NPC kits; the second is empty
  on player entries and 1 to 8 on some NPC kits.
- What an engine should do differently for `AutoAcquire` and
  `AutoAcquireLearnPath`. The populations separate cleanly and neither is ever
  false, but the client-side behaviour behind them is not observed.
- `ablAbilityDataRequiredToughness`: declared in the schema, on none of the
  entries read.
- Whether `ablPackageAbilitiesList` covers a class's whole kit. The packages
  name the abilities; an ability's effects, stuns, buffs and heals are separate
  effect records reached through `ablEffectIDs`, which `abilities.rs` reads.

## 10. Commands

```
OPENHERO_GAME_DIR="<install>" \
  cargo run --release -p swtor_world --example ability_map
```

Prints one line per entry: package, grant level, ability record name, English
name and the entry's other numbers. With `CARGO_TARGET_DIR` pointed at a built
tree it compiles in about thirty seconds from a fresh worktree, and runs in
about six seconds.

The report built from it on 2026-12-02 has 2,696 lines covering the 8 base classes, 16 advanced classes and 48
disciplines. It stays outside the repository because the repository ships no
game names.
