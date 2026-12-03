# Mods: packages over the override folder

**Status: the manifest is read; the rest is design.**
`crates/tor_vfs/src/package.rs` reads a `mod.txt`, puts the packages it finds
in load order and reports what is wrong with them (`tor check` lists them,
with each mod's fingerprint); `overrides::scan` reads a package's `files/`,
leaves the rest of the folder alone, and folds each package's own changes —
its files and its `records/*.txt` — into a number of its own. **Nothing
applies `records/`, `looks/` or `data/` yet**, and new records (4.6) are not
parsed yet either, so sections
4, 5 and 7 are still a draft — written down so the next piece has a shape to
fit, and so a mod author can read where this is going.

The override folder stays what it is: OpenHero's own folder of loose files,
matched to game files by name hash, read in place, never written back into
the install (`docs/DESIGN.md` §6, `crates/tor_vfs/src/overrides.rs`). That
layer can only *substitute a file*. It cannot change behaviour, cannot edit a
record inside a bucket of a thousand objects, and cannot reach `data/`, which
is compiled in. So a **mod is a package** that lives in the folder and is
allowed to say more than "replace this file".

- [1. A package](#1-a-package)
- [2. `mod.txt`](#2-modtxt)
- [3. Order, conflicts, fingerprints](#3-order-conflicts-fingerprints)
- [4. Record overlays](#4-record-overlays)
- [5. Data patches](#5-data-patches)
- [6. Notices](#6-notices)
- [7. A worked package](#7-a-worked-package)
- [8. What this still cannot do](#8-what-this-still-cannot-do)
- [9. Open questions](#9-open-questions)

## 1. A package

A directory in the override folder that contains a `mod.txt` is one mod:

```
override/
  sith-tuning/
    mod.txt                     # the manifest (section 2)
    files/                      # optional: replacements, today's three rules
      resources/art/.../x.dds   #   nested path
      0123456789abcdef.dds      #   by name hash
      x.dds                     #   flat, KOTOR style
    records/                    # optional: field edits to named records
      force_lightning.txt
    looks/                      # optional: appearance records (see 4.5)
      jaesadark.txt
    data/                       # optional: patches to our own text data (5)
  x.dds                         # still a loose file: an anonymous edit
```

- **Paths under `files/` resolve exactly as they do today**, with the same
  three naming rules and the same `Notice`s, only measured from the package
  root instead of the override root.
- **Everything else in a package is mod data**, not a game file. A `data/`
  folder in a package is *not* the same thing as paths under `files/data/`.
- **A folder without `mod.txt` is not a package.** It keeps working the way
  it does now: its paths are nested paths, so `override/x/resources/…` is a
  new game path, as it is today. Nothing in players' existing folders
  changes meaning.
- **Loose files at the folder's root stay anonymous edits**, and they win
  over every package (section 3). That is the quick hand-fix that should not
  need a manifest.

A package's own folder name is not part of its identity once `mod.txt`
exists; the manifest's `id` is (section 2), and a mismatch is a notice.

## 2. `mod.txt`

Same shape as the project's other text formats (a `Profile`, a rotation, an
appearance `Record`): one key per line, the first word is the key, `#` to the
end of the line is a comment, blank lines are ignored. UTF-8, LF. A line the
reader cannot make sense of — an unknown key, a key twice, a missing or
malformed `id` — skips that package with a notice (`PackageBroken`, naming
the line) rather than guessing at half a manifest; the other packages load,
and the game still runs.

```text
# sith-tuning/mod.txt
id sith-tuning                           # stable identity; [a-z0-9][a-z0-9._-]*
name Sith Tuning                         # what the mod list shows
version 0.3                              # free text, for the list
author nobody                            # free text
description Shortens Force Lightning and widens its zap.
affects sim                              # cosmetic (default) or sim
requires base-traits                     # ids that must also be present
after core-hud                           # ordering only (section 3)
```

| key | required | holds |
|---|---|---|
| `id` | yes | The mod's identity. Lower case, `[a-z0-9][a-z0-9._-]*`. Not the folder name (that may be renamed); a mismatch is a notice. |
| `name` | no | Display name; `id` if absent. |
| `version` | no | Free text. Compared only for a human reading the mod list. |
| `author` | no | Free text. |
| `description` | no | One line, for the mod list. |
| `affects` | no | `cosmetic` (default) or `sim`. Says whether this mod can make two players' simulations differ. |
| `requires` | no | Comma- or space-separated ids that must also be present; a missing one disables this package with a notice. |
| `after` | no | Comma- or space-separated ids this package must load after. Ordering only: it does not imply `requires`. |

**`affects` is checked, not trusted.** A package that declares `cosmetic`
but carries `records/` or `data/` is reported: those edit values the sim
reads, so the declaration is wrong even if it was not meant as a lie. Only
`files/` is safe to call cosmetic (a texture, a mesh, a sound).

Deliberately absent for now:

- **No engine or game version range.** Patches are handled by content, not
  by location (`docs/DESIGN.md` §2): records are named, not numbered, and
  overlays are guarded against the values they were written for (4.4).
- **No `enabled` key.** Being in the folder is being on. A disabled mod is
  moved out of the folder, which is also how it is removed (the README's
  rule, unchanged).
- **No dependencies with versions.** An id is either present or not; mod
  packaging is not a solver.
- **No script block.** See section 8.

## 3. Order, conflicts, fingerprints

**Order** is implemented (`package::scan`), and it is what `tor check` prints.
A package's effect is applied in a fixed order, so the same folder always
produces the same game:

1. Packages with no ordering relation, by `id`, ascending.
2. `after` edges are honoured on top of that.
3. A cycle is a notice, and its members are then ordered by `id`.
4. Loose files at the folder root last, over everything.

Only the last writer for a given target wins, and "later" is this order, not
directory-listing order. `overrides::walk` already sorts entries; the point
is that the rule must stay stated, because a mod set whose result depends on
the file system is not reproducible.

**Conflicts** are reported, not resolved silently: two packages replacing
the same file hash, or setting the same record field, produce one
`PackageConflict` naming the target, the winner and the loser. Overlapping
is sometimes intended (a patch on a patch), so it stays allowed — the notice
is so the player can see why their edit did nothing. Not implemented yet:
today a later package simply wins in load order.

**Fingerprints are per mod, and built.** `overrides::fingerprint` folds
`(hash, size, checksum)` for every replaced file into one number: the whole
set's, which is the manifest's `override` line and the cheap co-op compare.
Each package folds the rows for the files it won in its own `files/`
(`overrides::Scan::packages`) together with one row per `records/*.txt`,
keyed by its name and hashed by its contents (`overlay::scan`), into one
`Package::fingerprint` — one number over everything that mod changes, so an
overlay-only mod is a mod like any other and never reads as the stock game.
A `files/`-only mod's rows did not change, so its number stays what it was.
Loose files at the folder's own root get a number too, named `_local` — the
package order's last entry:

- Co-op compares the set first (one number).
- When it differs, each side compares per-mod numbers (`Install::mods`,
  `package::differing`) and names the ids that differ, including a mod only
  one player has.
- The manifest carries one line per mod (`mod.<id>` and a hex number), so the
  same naming works between runs and in a log.
- A mod declaring `affects sim` is the one to look at first when they differ.
  Nothing calls that out in play yet.
- Caches are still keyed by content (`ContentKey`, §1), so a changed mod
  invalidates exactly what it changed.
- The number is over the overlay files as written, not over what they do:
  two mods whose text differs but which end up setting the same value still
  differ. Comparing the effect instead needs the records read, which is the
  record-side hook.

## 4. Record overlays

The reason this exists: a game file is either replaced whole or not at all,
but a bucket in `swtor_main_global_1.tor` holds around 1,100 mixed objects.
Replacing the bucket to change one ability's cooldown would mean shipping
the game's data — which this project does not do (README: no game data is
included, nothing is extracted) and cannot keep in step with a patch. An
overlay edits the record by name, at read time, from a few lines of text.

**Status: read, not applied.** `tor_vfs::overlay` parses the files, checks the
grammar and merges the layers into a `Plan`, but has no record to hand one to
yet: nothing in play is changed by an overlay. `tor check` reports
`OverlayBroken` lines and lists guardless overlays. The record-side hook is
`Install::overlays()` plus an implementation of `overlay::Record` beside the
GOM reader, which owns the field ids and names.

### 4.1 Where they live

`records/*.txt` in a package. One record per file. The file's name is free
form and carries no meaning — `force_lightning.txt` is fine — because the
record is named inside it. One record per file keeps a diff readable and an
error locatable. Read: `overlay::scan` takes every `.txt` there in file-name
order and ignores anything else, so a README beside them is not a broken
overlay. Loose files at the folder's own root stay game files (§3).

### 4.2 Grammar

```text
# override/sith-tuning/records/force_lightning.txt
record abl.sith_warrior.force_lightning   # exactly once, the record edited
check ablCooldownMs 15000                 # guard: the value it was written against
set ablCooldownMs 12000                   # replace a field
set ablDamage[0].standardDamageMul 1.15   # a field inside a list entry
add ablEffects ref fx.zap                 # append to a list
remove ablEffects fx.old                  # drop a matching list entry
unset ablTargeting.requiresTarget         # cancel earlier writes: the game's value shows
disable                                   # treat the record as absent instead
```

| line | meaning |
|---|---|
| `record <fqn>` | The record this file edits, by its fully qualified name (`abl.*`, `npc.*`, `npp.*`). Required, first, once. |
| `check <path> <value>` | A guard: the base value this overlay was written against. On a mismatch the whole file is skipped with `OverlayStale` (4.4). |
| `set <path> <value>` | Replace the field at `path`. |
| `add <path> <value>` | Append to the list at `path`. |
| `remove <path> <value>` | Remove the list entry at `path` matching `value`. |
| `unset <path>` | Cancel every earlier write of `path` in the plan — a lower-loading mod's as well as this one's — so the base record shows through. It does not restore another mod's value: a later package that disagrees with a value removes it for the whole set, which is the same rule as a later `set` winning. |
| `look <file>` | Wear the appearance record at `looks/<file>` over the record's own slots (4.5). A bare name, never a path. |
| `disable` | The engine treats the record as absent for this mod set. Overlay-level, so nothing in an archive moves. |

`disable` with a `set` or a `look` in the same file is a `Notice`: a disabled
record has no fields to set and no look to wear.

### 4.3 Paths and values

A path is field names from the record down, with `[key]` or `[index]` for
list entries, and `.` between levels:

```text
ablCooldownMs
ablDamage[0].standardDamageMul
ablEffects[zap].magnitude
nppAppearanceSlotList[head].appAppearanceSlotModelID
```

- **Names, not ids.** The GOM's field ids (`…1694070055`) renumber across
  patches; the names (`appAppearanceSlotModelID`) do not, and §2 says look
  things up by name. A numeric id is accepted only as a fallback for a field
  the schema cannot name yet, and using one is a notice.
- **`[key]` before `[index]`.** A key is stable (a list entry's name, or the
  name a reference resolves to); an index is a position in the base record
  and moves when a patch inserts something. `[index]` is allowed, guarded
  only by a list-length `check`.

Values are written as text and typed by the field they land in:

| value | example | note |
|---|---|---|
| integer | `12000`, `-1` | |
| float | `1.15` | |
| string | `"Sith Tuning"` | quoted when it holds spaces or `#` |
| name / reference | `ref fx.zap` | resolved to an id at load, so the overlay never carries a number a patch could renumber |
| enum member | `enum Force` | by name; an unknown member is a notice |
| list | `[1, 2, 3]` | for a whole-list `set` |

A field that does not exist, a type that does not fit, or a reference that
does not resolve is a notice and the line is skipped — the rest of the file
still applies. One broken line must not cost the player the mod. The parser
holds to that: an unreadable line is an `OverlayBroken` with its line number
and the good lines still become a layer.

**Names are the ones the code has.** A path's first step resolves through
`fmt_swtor::gom::known`, which today names eight ability fields (`cooldown`,
`force_cost`, `action_point_cost`, `max_range`, `animation`, `effect_visual`,
`self`, `rank`). So an ability overlay writes `set cooldown 12.0`; the
`ablCooldownMs` spelling in §4.2 is the schema's, kept to show the shape a
path takes, and the install's schema file does not carry it (§2 names). The
same holds for `[key]`: a key is a name the reader can resolve, not text it
can guess.

### 4.4 Layering and staleness

- **Overlays stack.** Layer order is package order (section 3); the last
  writer for a path wins. `unset` drops every earlier write at that path,
  whichever layer wrote it, so the base comes back — a layer sees the merged
  plan, not its own history, and the load order's last word deciding is the
  same rule that makes a later `set` win.
- **Guards are how a mod survives a patch.** `check ablCooldownMs 15000`
  says "I was written against this". If the game now says 16000, the file is
  skipped whole, and `tor check` reports `OverlayStale` with the path, the
  expected and the found value. That is the same rule as everywhere else in
  the project: notice, don't guess — a silently applied stale overlay is a
  mod quietly changing the wrong number.
- **Guards are optional, and a guardless overlay is honest about it**: it
  applies whatever the value is. `tor check` lists overlay files with no
  `check` line so a player knows which mods will follow a patch blindly.
- **The merge is implemented.** `overlay::Plan::build` takes the layers for
  one record and the base record, skips a stale layer whole, lets a later
  `set` replace an earlier one for the same path, and drops a path an `unset`
  cancelled; `Plan::apply` is what a reader calls on its field tree. A guard
  is evaluated there, against the base, because the base values are the
  reader's; `tor check` cannot judge staleness yet and says nothing about it.
- **Applied where records are read**, between the GOM reader and whoever
  asked for the record (`Install::read`/`read_hash` stay the only
  interception points for files; overlays hook the record lookup beside
  them). The archive is never modified, and nothing is written back.

### 4.5 Restyles are overlays

`docs/DESIGN.md` §17 wants a saved NPC restyle to be an override. With this
format it is a thin layer rather than a second mechanism:

```text
# override/sith-tuning/records/jaesadark.txt
record npp.companion.sith_warrior.jaesadark
look jaesadark.txt
```

`look <file>` applies an
`fmt_swtor::appearance::Record` — the format read and tested in
`crates/fmt_swtor/src/appearance.rs`: `body`, `slot`, `remove` lines — over
the record's own slots, from `looks/` in the package.
It names only what it changes, which is exactly `Record::apply`. The same
`Record` describes the player's own face, so §15's dye and transmog work and
§17's NPC restyle share one format and one reader.

The reading is implemented. `tor_vfs::overlay` parses the `look` line, which
names one file — a bare name, never a path, so a mod cannot reach outside its
own folder — and `overlay::looks` reads the package's `looks/*.txt`, folding
each file into the package's fingerprint beside its `files/` and `records/`,
so a mod that only restyles a face is a mod like any other. `Plan::build`
carries the record's looks in load order and skips a stale file whole, the way
it does the field edits. `swtor_world::looks::apply` wears them over a base
appearance: a `look` names a file in its **own** package, so two mods may each
own a `face.txt`, and a file that is missing, unreadable or does not parse is
reported at its `look` line and skipped, the rest still applying. `tor check`
names a `look` whose file is not there (`LookMissing`) or cannot be read
(`LookUnreadable` — not text, or denied by its permissions), so a typo or a
half-copied file is caught before a run silently keeps the record's own look. What still waits is the
record reader: nothing decodes an `npp.` record's fields at run time yet, so no
run wears a look.

`look` and `set` on the same slot in one file is a conflict: `look` is
applied first and the explicit `set` wins. That notice waits with the reader,
because only the record reader knows which of its paths are slots.

### 4.6 New records

**Status: design only.** The parser does not read `new` or `from` yet, so
such a file reports `OverlayBroken` today, and nothing looks up a
mod's record.

A package can add a record of its own. A new record is a file in
`records/` written in the same grammar as an overlay. Only its first lines
differ:

```text
# override/storm-pack/records/chain_lightning.txt
new   abl.storm-pack.chain_lightning          # instead of `record`: a name nothing has yet
from  abl.sith_warrior.force_lightning        # optional: start as a copy of this record
check cooldown 15.0                           # a guard on the copied record (below)
set   cooldown 20.0
set   max_range 20.0
```

A new `npp.` record can also take a `look` line, the same way an overlay does
(4.5).

| line | meaning |
|---|---|
| `new <fqn>` | The record this file creates. It replaces `record`: a file has exactly one of the two, first, once. |
| `from <fqn>` | Optional; it must come straight after `new` if it is present. The new record starts as a copy of this one. Without it the record starts empty. |

Every other line means what it means in an overlay (4.2): `set`, `add`,
`remove`, `look` and `check` work on the new record's fields. `unset`
and `disable` make no sense in the file that creates the record, and a
file that uses either is reported as `OverlayBroken`.

**Text, never the game's binary format.** A new record is never written as
bucket or prototype bytes. The text is parsed straight into the field tree
(`fmt_swtor::gom::fields::Fields`) that the game's own records decode into,
and the record lookup hands it out beside them (4.4). Engine code never sees
a game record's bytes, only its `Fields`, so nothing downstream can tell the
two apart, and no bucket writer is needed. This works for the reasons the
overlay grammar works: an author can write the file by hand, a diff of it
can be read, and every error has a line number. Names and references are resolved when
the record loads, so a patch that renumbers ids breaks nothing.

**The name says whose it is.** A new record's fqn is
`<kind>.<package id>.<rest>`. The kind is one the game already uses (`npc`, `npp`,
`abl`, …), because the reader for that kind decides what the record does,
and the second part is the `id` from the package's `mod.txt` (§2).
Package ids can contain dots, so the test is a prefix match: the
name starts with the kind, a dot, the package's own id and another dot.
Two packages can never create the same name, and anyone who reads the name
can tell which mod made it. A name that does not follow this pattern
is `RecordOutsidePackage` and the file is skipped. A name the game already
has is `RecordExists` and the file is skipped. Editing a game record is what
`record` is for, and `new` never shadows one.

**`from` is how a record stays small.** A game record carries many fields, and
most of them have no name yet (4.3). A copy keeps every field the
copied record has, including the ones nobody can name, so the file only
needs the lines that differ. Rules:

- The copy is the source record as the packages loaded **before** this one
  leave it: the base game, with their overlays applied. Overlays from this
  package or from later ones are not included in the copy. They can still edit the new
  record itself by its own name.
- `from` may name another package's new record if that package loads
  earlier (`after` or `requires`, §3). If the source is missing, or loads
  later, the result is `RecordFromMissing` and the file is skipped.
- `check` lines are tested against the copy, before any `set` in the file.
  They work as patch guards (4.4): a game update that changes the copied record
  makes the new record stale (`OverlayStale`), so it is not built from a
  source that has changed under it. The whole file is skipped.
- A copy is taken once. A record copied from one that is itself a copy is
  fine, but a cycle (`a` from `b`, `b` from `a`) is `RecordFromCycle` and
  every file in the cycle is skipped.

Without `from`, the record has only the fields the file sets. The reader for
that kind decides whether this is enough. A missing field the reader needs is
reported as `RecordIncomplete` when the record is read, not when the file is parsed,
because only the reader knows which fields it requires.

**Ids.** The engine refers to records by 64-bit id as well as by name, so a new record
needs an id too. Its id is worked out from its fqn by a fixed hash and placed in
a range that `tor check` confirms the install does not use. The same name
always gives the same id, on every machine and across game patches, so a save
or another mod can store it. Mod files never contain a numeric id: other
records refer to a new record by name (`ref abl.storm-pack.chain_lightning`), the
same way they refer to the game's records.

**After it is created** a new record is like any other record:

- A later package can edit it with an ordinary `record` overlay, guards
  and `disable` included.
- Nothing in the game points to a new record by itself. A new NPC appears only when an overlay
  on a spawner (or a quest step, or a conversation) references it, and a
  new ability is used only when a package or a class bar lists it. So new
  records and overlays ship together, and new records need overlays to work.
- A record can only do what its kind's reader already does with the fields
  it is given. A new ability whose effects the combat code does not
  handle is a valid record that does nothing. New behaviour is still engine
  code (§8).
- Two files in one package that create the same fqn are reported as `RecordDuplicate`,
  and neither file loads. Because the fqn contains the package id, this can only
  happen inside a single package.

**Where the engine has to change** for this to run (this does not change the format):
`swtor_world::catalog::PrototypeCatalog` is where records are found by name
and by id, so mod records join its indexes. The few places that read
buckets directly instead of asking the catalog (`tor`'s record listings,
the Flash HUD's colour table) have to move onto the catalog so they see mod
records too. Display text, such as an NPC's on-screen name, waits for a
package string table (§9).

## 5. Data patches

OpenHero's own text data — the motion vocabulary, rotations, control profiles
— is compiled in or saved as text, and none of it is game content: an ability's
name, numbers and tooltip are read from the player's install at run time. A
package's `data/` folder is meant to close the gap the same way overlays
close it for records: **a patch against the compiled default, not a whole
replacement file.**

The grammar is the overlay grammar with different targets (`record` becomes
the entry being patched: an ability id, a motion, a rotation name),
so a mod changes an ability's group or a rotation's priority order in a few
lines, and a stale patch is noticed instead of replacing the default
outright. Not specified field by field here; it waits until the combat
catalog is settled enough to say what is safe to patch (`docs/DESIGN.md` §16
wants the catalog's groups kept for this).

Worth saying plainly: this section is the one that makes a *feature* a mod.
A rotation is already text, and an ability's numbers are the install's own and
are patched at the record (with an overlay), never copied into `data/`; once
`data/` patches exist, such a feature ships as a package and is an example of
the format at the same time. The behaviour around those
numbers — the one-button rotation, the action style's block and stagger
(§7), umbrella abilities (§16) — stays engine Rust behind a `sim::Rules`
option, because a folder of data cannot invent a rule.

## 6. Notices

Following `tor_vfs::Notice`, reported by `tor check`, never fatal:

`OverlayStale`, `OverlayRecordMissing`, `OverlayFieldMissing` and
`OverlayBadValue` need a record to judge, so they arrive with the record-side
hook, not with the parser. Every row that says **planned** is a shape the
code is written to emit, not one it emits yet: those four, and
`PackageConflict` (section 3). The reader's own archive notices
(`UnknownArchiveVersion`, `Unreadable`, `Incomplete`) are about the install
rather than a mod, and the loose files outside a package
(`OverrideAmbiguous`, `OverrideUnmatched`) are about the override folder
rather than a package, so neither is repeated here.

| notice | when |
|---|---|
| `PackageBroken { dir, line, message }` | `mod.txt` unreadable, unknown key, bad `id` |
| `PackageDuplicateId { id, dirs }` | two packages claim one `id`; the first by path loads and the second is disabled |
| `PackageMissingRequires { id, missing }` | a `requires` id is absent; the package is disabled |
| `PackageOrderCycle { ids }` | `after` cycles; members are ordered by `id` and play continues |
| `PackageConflict { target, winner, loser }` (**planned**) | two packages write one file hash or one record path |
| `PackageCosmeticButSim { id }` | declares `affects cosmetic` but carries `records/` or `data/` |
| `PackageIdMismatch { dir, id, folder }` | the `id` is not the folder's name; the id is the identity and the package still loads. Informational: `tor check` exits 0 |
| `OverlayBroken { file, line, message }` | a `records/` line that cannot be read; that line is skipped |
| `OverlayRecordMissing { file, record }` (**planned**) | the named record is not in the base game (renamed or removed by a patch) |
| `OverlayFieldMissing { file, path }` (**planned**) | the path names no field |
| `OverlayStale { file, path, expected, found }` (**planned**) | a `check` failed; the file is skipped |
| `OverlayUnguarded { file }` | an overlay with no `check` line, listed so it is known. Informational: `tor check` exits 0 |
| `OverlayBadValue { file, path, message }` (**planned**) | wrong type, unknown enum member, unresolvable `ref`; that line is skipped |
| `RecordOutsidePackage { file, record }` (**planned**) | a `new` name that does not start with `<kind>.<package id>.`; the file is skipped (4.6) |
| `RecordExists { file, record }` (**planned**) | a `new` name the game already has; the file is skipped |
| `RecordDuplicate { record, files }` (**planned**) | two files in one package create the same name; neither loads |
| `RecordFromMissing { file, from }` (**planned**) | the `from` record is not there, or its package loads later; the file is skipped |
| `RecordFromCycle { records }` (**planned**) | `from` lines form a cycle; every file in it is skipped |
| `RecordIncomplete { record, field }` (**planned**) | the reader needs a field the new record does not have; reported when the record is read |

## 7. A worked package

The manifest and `files/` work today; `records/` and `looks/` do not.

```
override/sith-tuning/
  mod.txt
  files/resources/art/dynamic/hair/index.xml     # a replacement, as today
  records/force_lightning.txt
  looks/jaesadark.txt
```

```text
# mod.txt
id sith-tuning
name Sith Tuning
version 0.3
author nobody
description Shortens Force Lightning, widens its zap, restyles one companion.
affects sim
after core-hud
```

```text
# records/force_lightning.txt
record abl.sith_warrior.force_lightning
check ablCooldownMs 15000
set ablCooldownMs 12000
add ablEffects ref fx.zap
check ablDamage 2
set ablDamage[0].standardDamageMul 1.15
```

```text
# records/jaesadark.txt
record npp.companion.sith_warrior.jaesadark
look jaesadark.txt
```

```text
# looks/jaesadark.txt
key npc.companion.sith_warrior.jaesadark
slot head 1000970 1583915
remove facepaint
```

What the player sees: `tor check` lists one mod, no notices, and co-op tells
a peer on the stock game that `sith-tuning` can change the sim.

## 8. What this still cannot do

- **Add or remove a record in a bucket.** A bucket's layout is fixed, and no
  package ever writes the game's files. `disable` makes a record absent,
  which changes what the engine sees, not the file. A package's own
  records (4.6) live beside the game's in the record lookup, never inside a
  bucket, so this needs no bucket writer. A writer that produces the game's
  own format is still §14's "readers that can write back", and only a future
  editor needs it.
- **Change behaviour by itself.** A package supplies values and, later,
  data patches. A new rule is Rust in `play`/`sim`/`viewer`, switched on by
  an option (§0). A scripting host (Rhai, WASM) is deferred until an extra
  needs logic the engine genuinely cannot express; the manifest has no
  script block on purpose, and adding one later is a new key, not a redesign.
- **Ship game content.** No extracted meshes, textures, audio or data in a
  package, ever (README). Examples shipped as mods contain only
  OpenHero-authored text.
- **Work without a hash dictionary for flat files.** Unchanged from today:
  flat matching needs names, so `check` says so and nested or hash names are
  the exact route.

## 9. Open questions

- The grammar of `areas/*.txt`, a package's edits to placed objects in an
  area. `docs/EDITOR.md` §5 lists what it has to cover; it is written here
  before any editor code that writes it.

- Whether `remove` on a list entry should match by value only, or also
  accept `ref`/`enum` forms for typed lists (proposed: it compares resolved
  values, so `ref fx.zap` and `fx.zap` mean the same entry).
- Whether a package should be able to declare a load-order *class*
  (`base`, `content`, `patch`) instead of only pairwise `after`, once more
  than a handful of packages exist.
- Whether `look` should also cover the player's own appearance record from
  a package, which would make a saved face shareable as a mod.
- Where a new record's display text comes from (4.6). Proposed: a package
  string table, `strings/*.txt`, keyed by the package's own names, checked
  before the game's tables, and a value form such as `text "Chain Lightning"`
  that adds an entry to it.
- Which id range new records use (4.6). It has to be one that a sweep of the
  whole install shows to be empty, and `tor check` keeps confirming that
  after each patch.
- How eagerly overlays apply: on every record lookup (simple, and content
  keying keeps the cost in the read) or cached per mod set (faster, one more
  thing to invalidate).
