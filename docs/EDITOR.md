# Editor suite: characters, conversations, levels and quests

**Status: plan only.** Nothing in this document is built except what
"Where it starts" says already exists. It turns the long-term wish in
`docs/DESIGN.md` §14 (a map and quest editor) into stages, with what
each stage needs before it can start. The effort sizes are rough, a sign of
scale and not an estimate anyone has checked.

- [1. Rules every part follows](#1-rules-every-part-follows)
- [2. What every part depends on](#2-what-every-part-depends-on)
- [3. Stage 1: characters](#3-stage-1-characters)
- [4. Stage 2: conversations](#4-stage-2-conversations)
- [5. Stage 3: levels](#5-stage-3-levels)
- [6. Stage 4: quests](#6-stage-4-quests)
- [7. Out of scope](#7-out-of-scope)
- [8. Open questions](#8-open-questions)

## 1. Rules every part follows

- **The editor's output is a mod package** (`docs/MODS.md`): a folder with
  a `mod.txt` and text files in `records/`, `looks/` and, for levels,
  `areas/` (§5). The editor never writes into the install and never writes
  the game's binary formats. Removing an edit means deleting its files.
- **One reader for the editor and the game.** The editor shows a record or
  an area through the same reader and the same overlay merge that the game
  uses, so what the editor shows is what the game plays.
- **Names and stable ids, never positions.** An edit names a record by its
  fqn, a conversation node by its number and a placed object by its instance
  id. Never by its index in a list (`DESIGN.md` §14).
- **Guards by default.** When the editor writes an overlay it also writes a
  `check` line holding the value it changed, so a game patch that changes the
  same value makes the edit stale and it is reported, not silently
  applied over the new value (`MODS.md` §4.4).
- **No game content in an export.** A package holds only what the author
  wrote: field values, names, placements and text. Never meshes, textures,
  audio or text copied out of the install (README).
- **Only offer what the engine can play.** The editor does not offer an edit
  whose result the game cannot run yet. A field whose meaning is unknown is
  offered only as part of "copy from an existing record", never as a value
  to type in.

## 2. What every part depends on

These come from `docs/MODS.md` and are needed before any editor output does
anything in the game:

1. **Overlays applied at run time.** The parser and the merge
   (`overlay::Plan::build`, `Plan::apply`) exist. Nothing calls them on a
   record the game reads yet (`MODS.md` §4.4).
2. **New records** (`new` and `from`, `MODS.md` §4.6): parsed, given their
   ids and returned by the record lookup.
3. **One record lookup.** `swtor_world::catalog::PrototypeCatalog` includes
   mod records. The places that read buckets directly (`tor`'s record
   listings, the Flash HUD's colour table) move onto it.
4. **A package string table** for new text (`MODS.md` §9, open question).
   Stage 2's new lines, and any new on-screen name, need it.

## 3. Stage 1: characters

**Size: small. Can start now.** This is the stage that ends with a usable tool soonest.

### Where it starts

`crates/looktool` (`openhero-look`) is already a basic character editor. It
is an egui window that lists the install's `npp.` records with a 3D preview,
changes robes, materials and accessories, and keeps several NPCs' edits in a
pending set until they are saved. Its output today is a zip for SWTOR Mod
Manager, meaning for the live game.

### Requirements

- **An OpenHero package export** next to the existing zip export, which stays: a
  folder holding a `mod.txt` (the id and name asked for once), one
  `looks/<npc>.txt` per edited NPC in the `fmt_swtor::appearance::Record`
  format, and one `records/<npc>.txt` overlay per NPC with
  `record <fqn>` and `look <file>`.
- **Opening a package again.** The tool reads an existing package's
  `looks/` and `records/` back into its pending set, so a mod can be
  edited later and not only created.
- **New NPCs.** "New NPC from this one" writes a `new npp.<mod id>.<name>`
  record with `from <the picked NPC>` and its look (`MODS.md` §4.6). The
  name is checked against the `<kind>.<package id>.` rule before it is saved.
- **Checking before saving.** Run the same checks `tor check` runs on the
  package being saved, and show their notices in the window.

### Limits

- Only appearance is understood well. An NPC's stats, faction and abilities
  are mostly unnamed fields, so they come only from the record copied by `from`.
- The game does not apply a look at run time yet: nothing decodes an `npp.`
  record's fields while the game runs (`MODS.md` §4.5). The tool's preview
  shows an edit, but the game will not until that reader exists.

## 4. Stage 2: conversations

**Size: medium. Needs items 1 to 3 of §2, and item 4 for new lines.**

### Where it starts

Every conversation prototype in the install decodes (17,081 of 17,081,
`fmt_swtor::cnv`). The reader knows each node's number, the nodes that
follow it, link nodes, the speaker, the voice bank and sound, and the
line's text reference. The game already plays conversations with stage
cameras, voice, lip sync and gestures.

### Requirements

- **A graph view** of one conversation: nodes and their links, each node
  showing its speaker and its line's text from the install's string tables.
- **Edits as overlays on the `cnv.` record**, by node number: relink a
  node, cut a node from a path, change who speaks. The overlay path
  grammar needs a `[key]` form for a node number (`MODS.md` §4.3).
- **New lines** as new nodes whose text is in the package's string table.
  They have no voice: subtitles only, and lip sync skipped.
- **Preview in place.** Play the edited conversation in the game's own
  conversation player from any node, so cameras and timing can be checked.

### Limits

- Camera instructions are found by their shape, not by field names, and are
  marked `[verify]` (`cnv.rs`). Editing them waits until the fields are named.
- The quest conditions a node checks are understood on one worked
  example. Editing them waits for Stage 4.

## 5. Stage 3: levels

**Size: medium to large. Needs §2's items 1 to 3 and a new format.**

### Where it starts

Areas are not records. They are binary files:
`/resources/world/areas/<area id>/area.dat` and one `<room>.dat` per room
(`fmt_swtor::area`). The reader is exact on the ship it was worked out on
(529 of 529 instances' properties parse to their stated length), every
placed instance has a stable u64 instance id, and the game draws areas
with their lighting.

### Requirements

- **A text format for area edits**, `areas/*.txt` in a package, specified in
  `docs/MODS.md` before any editor code is written. It follows the overlay
  rules (guards, names, a broken line is skipped and reported) and gives each
  placed instance, by instance id:
  move (position and rotation), remove, swap its asset, and add a new
  instance of an asset the area already lists. A new instance gets an id
  derived from the package and a name, like a new record's (`MODS.md` §4.6).
- **Applied when the area is read**, between the area reader and the game,
  the same place overlays sit for records.
- **Editor UI:** click to select an object in the area view, a move and
  rotate gizmo, and a list of the area's assets to place from.
- **Spawners:** placing and moving the instances that spawn NPCs,
  with the spawned record picked by name (an overlay or a new record).

### Limits

- Collision and walkable space for a moved or added object: whether the
  `physics` crate covers placed objects has to be checked before this stage
  is planned in detail.
- Terrain is not built yet (milestone 1), so outdoor areas can't be edited
  until it is.
- A whole new area built from nothing is beyond "basic" and outside this plan
  (§7).

## 6. Stage 4: quests

**Size: large. Blocked on milestone 7 (a mission that advances).**

### Where it starts

`fmt_swtor::qst` reads a quest's branches, steps and tasks, and each task's
state value, which conversations' conditions test. It was worked out on one
quest. Quest progress in the game is about 10% done: nothing moves a quest
forward yet.

### Requirements (when it is unblocked)

- A step and task list for one quest, edited through records (overlays on
  `qst.` records, and new `qst.` records with `from`).
- Wiring a step to what completes it (a kill, a conversation node, an
  arrival) and to what it changes: spawners shown or hidden, a conversation's
  starting node.
- Playing the quest from any step in the game, the same way Stage 2 previews
  a conversation from any node.

### Why it waits

An editor for quests the game cannot run would save files nobody can test.
This stage starts after milestone 7 makes one real quest advance.

## 7. Out of scope

- Writing the game's own binary formats (buckets, prototypes, `.dat`
  files). The editor's output is always a package. A writer that produces
  the game's format is the separate "readers that can write back" item of
  `DESIGN.md` §14.
- New meshes, textures, animations or audio. Packages carry no assets
  (README).
- Whole new areas, terrain sculpting and navigation mesh generation.
- Behaviour that the engine has no code for. New rules are engine code
  behind an option, or a script host later (`MODS.md` §8).

## 8. Open questions

- Whether the suite is one program with a tab per stage, or looktool for
  characters plus a separate editor built on the viewer for conversations
  and levels. looktool is egui with its own GL preview, and the viewer has
  its own renderer, so sharing a preview between them needs a decision.
- The exact grammar of `areas/*.txt` (§5), to be written into
  `docs/MODS.md` as its own section.
- Whether looktool's SWTOR Mod Manager export stays once the package export
  exists. Proposed: it stays, since it serves people playing the live game.
