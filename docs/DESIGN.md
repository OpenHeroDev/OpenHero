# Design rules

## 0. Faithful first

OpenHero's first job is to replicate SWTOR as it plays, combat above all,
so the game can be preserved and played in the years to come.

- **The default is the original.** Rules, numbers, camera, targeting and
  controls follow SWTOR's own. Where the game's files hold the answer
  (ability data, stat curves, effects), use them rather than invent.
- **Extras are opt-in and never change the original.** The action style
  (action camera, aiming, blocking and a set of extra rules), the
  KOTOR-style tactical mode and enhanced character models are always kept
  possible, but each is switched on by the player and lives beside the
  faithful game, not in place of it. The combat style option picks the
  style, and each extra rule of the action style has its own switch in
  `sim::Rules`.
- **Where SWTOR's own behaviour is unknown**, say so in the code (a
  `[verify]` note) and pick the closest documented behaviour, never an
  improvement.
- Assists that change nothing about the rules, such as the one-button
  rotation and gamepad support, are available in both styles.

## 1. Read the archives in place

- Each `.tor` is memory-mapped (`tor_vfs::Install::open`). Start-up reads
  only the file tables; the operating system pages in the parts actually used.
- A stored entry is a borrowed slice of the map: no copy, no decompression.
- A zlib entry is inflated in memory when asked for, that entry alone, and
  dropped when done. `read_prefix` inflates only the first bytes, for
  checking a file's magic and version.
- Nothing is written to disk from the archives. `tor extract` exists only
  to look at a single file by hand.
- Derived data that is slow to build (converted meshes, compiled shaders)
  may be cached, keyed by `ContentKey` (name hash, CRC, size). Raw SWTOR
  data is never cached.
- **Patching while open.** An archive whose file table points past its
  end (an interrupted or running patch) is skipped with a
  `Notice::Incomplete`. While running, `Install::changed_on_disk` lists
  archives whose size or time changed; the game checks it before loading
  an area and every few seconds, and stops reading them. On Windows the
  launcher can't change a mapped archive at all, so players close OpenHero
  to patch.

## 2. Survive game updates

- **Content, not location.** Caches and references use name hashes and
  `ContentKey`, never archive offsets or archive names, so a patch that
  repacks archives changes nothing.
- **Notice, don't guess.** Every reader checks the versions it knows
  (`myp::KNOWN_VERSIONS`, FaceFX class versions in `fmt_swtor::facefx`),
  reads on when the layout is unchanged, and reports a `Notice` either way.
  `tor check` prints them and exits non-zero, and says which archives
  changed since the last run (`manifest.txt`).
- **Names by hash, data by name.** The hash dictionary may lag a patch:
  `Install::unnamed()` lists what it does not cover. GOM records are looked
  up by their names (`abl.*`, `npc.*`), not numeric ids, which patches
  renumber.
- **Settings, not constants.** Anything a patch could retune (stat curves,
  ability numbers, mark conventions) is data or a `[verify]` setting, as in
  `swtor_prep`. Rotations are text files (`play::rotation::parse`).
- **Compression by content.** An entry's data is decoded by what it starts
  with (zlib or zstd), not only by its compression code, so a client that
  switches codec or code still reads. See `docs/REFERENCES.md` for what has
  been checked against real files.
- **Two clip formats.** Since game update 7.2.1 (64-bit client) a `.jba` is
  a `JAWB` version 2 file, a different layout from the old one;
  `fmt_swtor::jba::read` reads both. It carries no bone names, so which bone
  is which comes from the folder's `.mph` animation network
  (`fmt_swtor::mph`): a `MAWB` version 2 file of rigs, track maps and clip
  records, one per animation folder, naming every clip stored beside it.
  `Jba::name_bones` writes those names in, and the skeleton's own order is
  only the fallback; `tor clip` says which of the three happened.
- **Known files** (`tor_vfs::known`). `tor check` records a sample of a
  few files of each kind (by their first four bytes) on its first run. After
  a patch it compares them: a changed CRC with the same leading bytes is an
  ordinary content patch, changed leading bytes are flagged as a possible
  format change, and a kind of file never seen before is reported. It keeps
  comparing against the last good sample until warnings are dealt with.

## 3. Input: actions, not keys (gamepad first-class)

- `input` turns keyboard, mouse and gamepad into `Action`s. Gameplay and
  UI read actions only; both devices can be used at once, and the UI shows
  the prompts of the last device used (`Frame::last_device`).
- Gamepad bars by chord: triggers select one of four bars, face buttons
  pick slots (16 abilities, no mouse). D-pad and bumpers for dodge,
  interact, rotation and targeting. Every screen must be usable by focus
  navigation (kjk's `ui` crate works this way already).
- `gamepad()` is the classic scheme. Both triggers select bars, which gives
  16 slots.
- `gamepad_action()` is the scheme for the action camera. The left trigger
  blocks or aims and the right trigger attacks. The face buttons use
  abilities 1 to 3 and jump. The bumpers are modifiers for abilities 4 to
  12 and for the one-button rotation. `ACTION-CAMERA-DESIGN.md` lists every
  button.
- Control schemes are `Profile`s (data), saved and loaded as text files in
  OpenHero's settings folder (`input::settings_dir`). The viewer's options
  screen (`viewer::options`) adjusts mouse sensitivity, stick speed, dead
  zone and invert-Y, and rebinds by pressing the new key or button; a
  broken settings file is reported and the defaults used for that run.

## 4. One path for every way of playing (both styles)

- `play` turns actions into `Intent`s, the only thing the sim applies.
- **Classic camera:** free cursor, tab targeting (`targeting::cycle`),
  orbit while a mouse button is held.
- **Action camera** (modelled on Guild Wars 2): the cursor is locked and the
  character faces the camera. The enemy at the crosshair becomes the target.
  That target is sticky (`targeting::Soft`), so another enemy has to be
  clearly nearer the crosshair to take over. The player can lock it. Using
  an ability turns the character to face its target first
  (`targeting::face_yaw`). `ShowCursor` frees the cursor for the UI while
  held. Telegraphs (ground shapes for enemy attacks) belong in the renderer.
- **One-button rotation:** `play::rotation` reads a priority list and
  suggests the next ability from what the player's own UI shows. The
  rotation button uses it through the same `Intent::Use`; the bars can also
  just highlight it. It never moves, targets or acts faster than the global
  cooldown.
- **Ability queue** (`play::queue`): an ability or rotation press up to
  400 ms before the global cooldown or a cast ends is held and used the
  moment it can be; earlier presses are dropped, and a newer press replaces
  a held one. A held rotation press decides its ability when it fires.
- The sim stays deterministic (as kjk's is, and `swtor_prep::combat`), so
  co-op and replays work whatever mix of these the players use.

## 5. Later: import a player's own SWTOR interface and hotbars

Not a priority, but keep the UI and bars shaped so it can be added.

- **Interface layouts.** SWTOR's interface editor saves layouts as XML in
  the player's local settings folder (`%LOCALAPPDATA%\SWTOR\swtor\settings\GUIState`
  on Windows [verify]). Read them like any other install file: in place,
  never copied into OpenHero's own folders, and with unknown elements
  reported, not fatal.
- **Hotbars and keybindings.** Where SWTOR keeps which ability sits in
  which slot is not confirmed: per-character files in the same settings
  folder, or the game's servers [verify on the owner's machine]. If they
  are server-side only, the import is limited to what local files hold.
- **What it maps onto.** Layout positions go to the HUD's element anchors;
  bar slots go to `input::Action::Slot { bar, slot }` plus the ability in
  that slot, keyed by its `abl.*` name (`play::AbilityId`), so a SWTOR
  bar's contents land on the same bar here; SWTOR key names go to
  `input::Source::Key`. The gamepad schemes keep their own bars, with an
  option to fill them from the imported first bars.
- Build the HUD with this in mind: element positions as data (anchor,
  offset, scale), not code, so an import is a file, as profiles are.

## 6. Addons: the override folder

Loose files in OpenHero's own override folder win over every archive
(`tor_vfs::overrides`; the folder and naming rules are in [`PLAYER-GUIDE.md`](PLAYER-GUIDE.md#addons)).

- The game's install is never written to; the folder is OpenHero's.
- Flat files (KOTOR style) are matched by file name only when exactly one
  game file has that name; nested paths and hash names are exact. Problems
  are `Notice`s, shown by `tor check`, never fatal.
- Addons enter the manifest (`override` line), so caches rebuild and co-op
  peers can be told their addons differ before the sim could diverge.
- `Install::rescan_overrides` reads the folder again, for an in-game addon
  list or reloading while modding.

**The design rule: addons are packages; the folder is storage.** A directory
in the override folder with an `addon.txt` is one addon. The manifest is read today
(`tor_vfs::package`); record overlays are read and merged into a plan
(`tor_vfs::overlay`) but nothing hands them a record yet; `data/` patches are
still design. The whole format is in [`docs/MODS.md`](MODS.md):

- **A package says what it is** (`id`, `version`, whether it can change the
  sim, what it needs, what it loads after). Two addons that touch one file are
  then reported with a winner and a loser, in a fixed order — never ordered
  by the file system, which would make the same folder play differently
  twice. A loose file at the folder's root stays an anonymous edit and wins
  over every package, so a quick hand fix still needs no manifest.
- **The folder alone cannot change behaviour, and cannot edit a record.**
  It is a byte-for-byte substitution keyed by name hash (`overrides::scan`),
  while the game's records sit in buckets of about 1,100 objects
  (`swtor_main_global_1.tor`) and our `data/` is compiled in. So a package
  may also carry **record overlays**: field edits to a record named the way
  §2 looks things up (`abl.*`, `npp.*`), applied when that record is read
  and guarded against the values the overlay was written for — a mismatch is
  skipped and reported, not applied. A new record, or a new rule, is still
  engine Rust; the addon supplies the values it is tuned with, and an extra is
  switched on by an option (`sim::Rules`), as §7 does.
- **Each package is fingerprinted on its own**, so co-op names the addon that
  differs instead of only saying the sets differ, and an addon that declares it
  can change the sim is called out before play.
- **Extras are built this way first** (§0: anything beyond the original's
  features). A feature added later ships as a package, so it is both a
  feature and a worked example of the format, and its numbers are editable
  without a rebuild. Packages carry no game content, only our own text.

## 7. The opt-in action style

[`ACTION-CAMERA-DESIGN.md`](ACTION-CAMERA-DESIGN.md) has every rule, number,
control and setting of this style. The version from 29 December 2026 has not
been tested in the game yet.

The style is off by default (§0). The player switches it on with the combat
style option, which turns on the action camera and the action control schemes.
Each style keeps its own saved controls.

**The design rule** is that the player's aim picks the target and SWTOR's own
math decides the result. The model is the action camera of Guild Wars 2.

**The extra rules** each have their own switch in `sim::Rules`. They are dodge
rolls, blocking, light and heavy attacks, bash, break free, off balance,
combat sprint, free aim, an aiming bonus and headshots. The default preset
turns on blocking, dodge rolls and free aim. In the Classic and Tactical styles all ten
are off, whatever the player has saved.

**Free aim** is one of those switches. With it on, an ability with no target in
reach goes straight ahead (`Aim::Facing`). The sim strikes the first enemy in
reach along that line (`World::along`), or nothing (`Event::Whiffed`). An
attack at nothing still costs its resource and starts its cooldown, but it
builds nothing. Leaps, pulls and abilities that do no damage need a target. With the
switch off, an ability aimed in a direction goes to the target, as in SWTOR.

**Blocking** is for melee characters. Ranged characters aim with the same
button. A block covers the front half circle.

| Enemy attack | What a block does | The answer |
|---|---|---|
| Ordinary weapon attacks | lets 50% through | block, or ignore |
| Heavy wound-up blows and charges (`Defence::Staggers`) | lets 50% through and **staggers the attacker** | block during the wind-up |
| Instant single-target Force and tech attacks | lets 65% through | block, or ignore |
| Force and tech attacks with a cast time, and their area attacks | nothing | interrupt, or move |
| Attacks on a patch of ground | nothing | move |
| Any attack from a boss or champion (`staggerable: false`) | works as above, but never staggers | |

- A block raised less than 0.25 seconds before the hit lets 25% through.
- Blocked hits cost the class's own resource. Focus and Rage users can borrow up
  to 3 points. The other rules cost nothing and have waiting times of their own.
- A stagger stops the attacker for 1.5 s and breaks its cast. The attacker
  can't be staggered again until 10 s after the stagger began.
- Blocking halves movement speed, breaks off a cast and allows no abilities
  while held.
- Interrupts (`AbilityDef::interrupts`) are SWTOR's own and work in every
  style. They break an interruptible cast and lock that ability for a while.

**Cover spots** are part of SWTOR and work in every style. Snipers and
Gunslingers roll to the spots that the area files place. Low cover hides a
character of any class who crouches behind it.

**The ability wheel** is an option for every style and is off by default.

**The crosshair** uses SWTOR's own art and shows only in combat.

Most numbers of this style are placeholders to tune in play.

## 8. The opt-in tactical style: pause and line up actions

The third combat style, off by default. The pause and the player's own line of
actions are built; `KOTOR-TACTICAL-MODE-DESIGN.md` has the details and what
comes next (auto-pauses and the party). The whole plan:

- **Pause** at any time; the sim simply isn't stepped, so this costs the
  deterministic sim nothing. In co-op, a pause would need everyone's
  agreement or a host's rule.
- **An action queue per character** shown on screen, filled while paused or
  running, each action used when the last finishes (a longer
  `play::queue`).
- **Auto-pause options**: on a new enemy, a party member's low health, the
  queue running dry.
- **A KOTOR-like combat interface**: target-centred action menus rather
  than hotbars. It reads the same `Action`s and sends the same intents, so
  it is one more front end, not another combat system.
- **Party control**: switching which character the player drives.

## 9. Later: optional enhanced character models, with real-time morphing

An option, off by default, for more detailed characters than the
original's, with shapes that change smoothly in real time. The original
models stay the default, and this never changes the sim: it's cosmetic,
so co-op players can use different settings.

- **What the original does.** A character is assembled from discrete
  parts: one of a few body types per species and gender, and head
  "sliders" that each pick one of a fixed set of meshes, textures or
  materials (the Slicers wiki's PCS node tree pages describe this). There
  is nothing in between two choices.
- **Morph targets.** Where two of the game's variants share a mesh's
  vertex layout, the difference between them is a morph target (a blend
  shape), worked out at load time from the player's own install and never
  shipped. A slider can then blend continuously between variants, and
  shapes can animate: breathing, muscle flex, facial expressions beyond
  the FaceFX bones (`fmt_swtor::facefx` already drives the face bones and
  wrinkle maps). Bevy supports morph targets on skinned meshes.
- **Body types.** Body types use different skeletons, and their animation
  archives are separate (the `main_anim_humanoid_bfab`, `bfns`, `bmaf`,
  `bmns` archives in the 32-bit client: female and male, athletic and
  normal/slim builds). Morphing between body types needs the skeleton to
  morph too, or animations retargeted between them; a first version can
  stay within one body type.
- **More detail.** Optional higher-detail meshes or textures come from
  mods (the override folder), or from processing at load (subdivision,
  upscaled textures cached by content key, like other derived data).
- **Character creation.** The enhanced mode would show continuous sliders;
  a character saved with it falls back to the nearest original variant
  when shown with the option off.

Unknowns to settle with real files: how many variants actually share a
vertex layout, and how SWTOR's `.gr2` skeletons for the body types differ.

## 10. Later: a shared world state across a player's characters

**Strictly optional.** With it off (the default, always), each character
plays its own galaxy exactly as in SWTOR, and nothing here changes the
game; the faithful default never relies on it. In the spirit of WoW's
warbands: a
player's characters share one galaxy. Story quests one character finished
count as finished for the others, and choices made stay made.

The save layer has a world-event log and both views of it
(`swtor_story::save::query_personal` and `query_galaxy`), but only tests call
them. The game does not write the log, and there is no option for it.

The rule that shapes it: **nothing is credited to a character that didn't
do it.**

- **Every outcome is recorded with who did it.** World state is never a
  bare "this happened" but "this happened, done by this character, at
  this point in their story". Build world state this way from the start
  (slices 2 and on), even before the option exists, so it can be added
  without converting saves. With the option off, this is only bookkeeping:
  each character reads its own records and nothing else.
- **Two views of the same records.** The *galaxy* view (what is true in
  the world: a planet saved, a villain dead, a choice's consequences) can
  be shared. The *personal* view (what this character did: quest log
  completion, titles, achievements, companions' affection, dialogue that
  says "you did X", rewards) only ever reads the character's own records.
- **Dialogue and quests check which view they need.** A conversation that
  assumes "you killed him" needs the personal view; one that only needs
  "he is dead" can use the galaxy view. Where a line can't tell, the
  character is treated as not having done it; such lines are listed for
  hand review rather than guessed.
- **Class stories stay each character's own.** Only stories that more
  than one class shares (planetary arcs, expansions) can be shared.
- **Conflicts** (two characters made opposite choices): the player picks
  which one the shared galaxy follows, per story, and can change it; the
  personal records are never rewritten.
- **Per character, opt in or out**, so a character can play a story fresh.

## 11. Later: a ConsolePort-style default for gamepads

The owner's wish: the default gamepad scheme should follow the one the
ConsolePort add-on gives World of Warcraft, as the scheme players of a
tab-target MMO on a pad already know. In our words, its shape: face
buttons and the d-pad hold abilities, triggers and shoulders act as
modifiers that switch which set the face buttons fire, and menus, the
interface and conversation choices are driven by the pad itself rather
than a mouse. Our profiles already bind chorded bars (`input` crate);
this would become the shipped default for the faithful style, with the
current layout kept as an option. Not started; checked against the
add-on's own documentation when it is.

## 12. Later: a player's other characters as companions

The owner's wish, much later: bring one of the player's other characters
along as a companion (in a flashpoint, say), and perhaps switch to
playing it for a while. Like the shared world state (section 10) it is
**strictly optional** and off by default, and the same rule holds:
nothing is credited to a character that didn't do it. A summoned
character fights with its own abilities and gear (through the same sim
and companion AI as any companion), but quest progress, loot, rewards
and story choices stay with the character whose game it is; switching
hands over control, not ownership. Open questions for then: how a
summoned character's level and gear scale to the content, what it may
keep from the outing (likely nothing), and how a switch shows in the
interface. The game has no way to do this yet. A helper that places such a
character exists (`spawn_alt_companion` in `crates/openhero/src/spawner.rs`),
but nothing calls it.

## 13. Later: wandering "players" to fill large areas

The owner's wish: an option to add NPCs that look and move
like other players (wandering between points of interest, mounting,
stopping at vendors and terminals, now and then fighting nearby
enemies), so big zones and fleets don't feel empty without a real
population. **Optional and off by default**, like every addition beyond
the original. Built from the game's own parts: bodies, gear and
animations from the player's install, routes from the area's points of
interest and paths. They never take part in the player's story: no
quest credit, no loot taken, no blocking of objectives, and they never
affect the world hash, so co-op is unaffected.

A first version is built. The option in Preferences has four settings (Off, Low,
Medium and High) and is off by default. `OPENHERO_SIM_POP` sets it too. The
zones and their outfit pools are in `data/pop/`. They cover only the Republic
Fleet and the Imperial Fleet, and there only as a civilian crowd. The code for
questing groups, squads and PvP exists (`crates/sim/src/pop.rs`,
`crates/swtor_story/src/pop.rs`, `crates/viewer_area/src/pop.rs`) and is
tested, but no zone in the data uses it.
[`SIMULATED-POPULATION-DESIGN.md`](SIMULATED-POPULATION-DESIGN.md) has the
whole plan. Open: whether they can be grouped with (likely not).

## 14. Keep in mind now: ready for a future map and quest editor

The owner's wish, long term: a map and quest editor. Nothing is built
yet, but work done now should not close the door:

- **Readers that can write back.** Where we decode a format (areas and
  rooms, conversations, quests, string tables), keep enough of what we
  read (ids, field order, unknown fields kept as raw bytes) that a writer
  can later produce a file the game's own layout accepts, rather than
  only the parts we use.
- **Stable ids, not positions.** Refer to rooms, instances, nodes, quests
  and steps by the ids the data gives them, never by list index, so an
  edit that adds or removes something doesn't break references.
- **The override folder is the editor's output.** Edits land as files in
  the override folder (section on mods), never in the install, so a
  player can remove them by deleting files.
- **Data, not code, decides behaviour.** Quest steps, conversation
  conditions and spawners stay driven by game data read at run time, so
  an edited file changes what happens without a rebuild.

## 15. Later: transmog, with dye colours from a colour picker

The owner's wish: an option for a WoW/WildStar-style appearance system.
Any piece of gear the character has unlocked can be shown in a slot
while the equipped item keeps its stats; the look is cosmetic only and
never changes the sim. On top of the game's own dyes, the player can set
a garment's primary and secondary hues directly with a colour picker.
SWTOR recolours gear with per-area hue palettes (hue, saturation,
brightness and contrast; see the Slicers' notes on garment hues), so a
picked colour becomes a custom palette stored with the character, not a
change to game files. Optional and off by default.

The Wardrobe window is this system, and it is built.
[`WARDROBE-TRANSMOG-DESIGN.md`](WARDROBE-TRANSMOG-DESIGN.md) says what it does.

## 16. Later: consolidated abilities for the action and KOTOR styles

**Optional, off by default** (§0). Later levels hand a character twenty-odd
buttons; the faithful style keeps every one. In the action camera and the
KOTOR-style queue the player may instead switch on **umbrella abilities**: a
smaller bar where one button stands for a group of abilities that do the same
thing for the player, while every ability still exists in the sim.

- **One button, the best member.** Pressing an umbrella uses the
  highest-priority ready ability in its group — the umbrella group the
  install's own ability catalog (`swtor_combat_data::abilities`) gives it — with the
  same information the one-button rotation uses (`play::rotation`), scoped to
  that group. Nothing is merged in the sim: what fires is a real ability with
  its own id, cost, cooldown and animation.
- **Groups are by player-facing output**, not by name: single-target damage,
  area damage, damage over time, execute, interrupt, control, defence, taunt,
  the kinds of healing, cleanse, mobility, stealth, cover, threat, resource,
  group buff. The taxonomy is ours, a first pass to tune in play; a group is
  filled in from the install's own fields once the fields that tell one kind
  of effect from another are identified, never from a written list.
- **The bar shows the representative.** An umbrella icon shows the ability that
  would fire and its cooldown, so the player still reads real state; with
  nothing in the group ready it greys out. The mode's own slot count is
  unchanged (eight in the action pad).
- **KOTOR mode** queues an umbrella like any other action; expanding it into its
  members is a second press (hold, or the target menu), for a player who wants a
  specific tool.
- **Why it stays honest.** It is an input filter like the rotation: it chooses
  which ability to use and never changes what the ability does, so co-op peers
  on faithful bars get identical results.
- Built on the install's ability catalog (`swtor_combat_data::abilities`) and
  per-group priority lists, which can reuse the rotation text format with a
  `group` header instead of a `discipline`.

The umbrella abilities as described here are not built. The action bar has a
smaller step towards them: `play::bar::UmbrellaRole` gives each ability one of
a few roles (interrupt, defensive, area damage, mobility, execute, single
target), guessed in `ensure_action_bars_populated`
(`crates/viewer_combat/src/combat_input.rs`), partly from the ability's name.

## 17. Later: restyle any NPC and save it as a mod

The owner's wish: select an NPC in the world, change its outfit and
colours with the same interface as section 15, and save the result as an
override in the mod folder, so it applies whenever that NPC appears.
The edit is keyed by the NPC's (or its appearance's) id, written in our
own small override format next to the game's files rather than inside
them, and removed by deleting it. What an override holds is the same
`Appearance` record the player character uses, so the two share one
format: `fmt_swtor::appearance::Record`, text with a `body` line, a `slot`
line per slot and `remove` lines, applied over a base so it names only what
it changes. Ties into sections 14 (the editor's
output is the override folder) and 15 (the same appearance and dye tools).
The record format itself, and the `look` line that names one in a package,
are read today (`docs/MODS.md` §4.5, `swtor_world::looks::apply`), but the
game does not wear such a look yet. The look tool (`crates/looktool`) is a
separate program that edits an `npp.` record's slots in a window of its own and
saves the result as a mod. What waits is the editor inside the game, and the
record reader that wears a look at run time.

## 18. Later: a companion screen that is a place, not a list

**Optional,** off by default (§0). The companion panel is a list today. The
alternative is Dragon Age: Origins' camp: the player standing in the middle of
a backdrop, the unlocked followers spaced out around them, each one clickable.

- **Who appears.** Only the companions this character has unlocked, read from
  the install's own `npc.companion.*` records (`swtor_story::companions`). The
  same roster the party and role code use, so the screen adds no state of its
  own.
- **Placement.** Angles and distances are settings (§2), with a fallback ring
  that spaces however many there are. Past the count a ring comfortably holds,
  the backdrop pans or pages rather than shrinking everyone.
- **Selecting.** Click a companion and they are selected for use: they turn to
  face the camera, play the motion bound to their abilities
  (`data/abilities/motions.txt`: a motion is bound once per animation the
  install's ability records name, with the clip from the player's install, and
  every ability that plays the animation follows), and speak their bark.
- **The bark is the line they already speak when summoned**, taken from the
  player's install, so no audio is shipped and no new dialogue is written. It
  plays on selection, every time: that is the confirmation the click worked.
- **Captions for barks are optional and off by default** (a setting, §2).
  Without them the bark is voice only, which is how the game already summons
  them; with them, the line is drawn as a subtitle.
- **Keyboard and pad walk the same ring.** Focus moves between companions in
  ring order, confirm selects, back leaves (§4: one path for every way of
  playing).
- **What is shown:** name, role chip (the roster's legacy role, still
  changeable), weapon, where they were unlocked, and whether they are hurt.
- **The list stays underneath** as a plain view, for accessibility and for
  players who would rather read than click faces.

Presentation only: it selects through the same path the list does, so a fight
cannot tell which screen the player used. Not started.

## Queue

The first work list, in order. All five items are built apart from what each
one names as open. The text is kept because it explains how each part works and
what is still to check. What comes next is under
[where each slice stands](#where-each-slice-stands).

1. **Area and room reader** (`fmt_swtor::area`): areas and rooms read and
   checked on the Jedi Knight ship (every instance of every room);
   placements share the models' 10 m unit. The viewer assembles an area
   from the install (`OPENHERO_AREA`); the ship comes out about 57 by 22 by
   103 m. Placements' rotations are degrees, read as (pitch, yaw, roll):
   on the ship, upright furniture turns only by the second number
   (`model::placement_rotation`); the direction of positive yaw is still
   to check by eye. Props draw with their own materials: each part's
   `.mat` gives its diffuse, its gloss as roughness, its rotation map
   unpacked as a normal map (x in alpha and y in green, green-down flipped,
   z rebuilt — [verify] the channel order, from KJK's packed layout), a
   tested or blended material's cut-out from that same map's red,
   two-sided faces and an `EmissiveOnly` glow, with every file decoded once
   per run and a missing one named in the log rather than substituted. A
   recolourable material takes its own palette: its palette map, mask map
   and two palettes are decoded, the mask says which pixels each palette
   covers, and each shifts their hue, saturation, brightness and contrast
   (`swtor_world::palette`), so skin, hair, eyes and dyed cloth are not the
   flat colours the textures were painted in. The numbers are read as
   offsets, because a material with none reads as zeros and must change
   nothing; [verify] that, the mask's channels and the palette map's axis
   against a real head and a real garment, which is not done: the recolouring
   is checked on synthetic textures only, and no head or garment has been
   compared with the game's own render. A palette whose maps are not in
   the install is named in the log and leaves the texture's own colours
   rather than guessing a hue. `tor palette <mat>` prints all of that without
   a window — both palettes' numbers, the mask's channel ranges and coverage,
   the palette map's colours along its length, and the mean hue of the covered
   texels before and after — so each part of the guess above can be checked
   against a real head or garment before it is believed. `tor palette --area
   <id>` runs the same probe over every recolourable material the area places
   and repeats the ones that raise a doubt — a mask that covers no texel or
   every texel, green in the mask the model does not read, palettes that shift
   nothing with no palette map to lean on, a map missing from the install —
   so a whole area's recolouring can be judged at once instead of a file at a
   time. `tor palette --areas` sweeps every area the install names in one pass
   — areas are found by the names a hash dictionary gives, so without one it
   says so rather than sweeping what it cannot see — lines each area up, and
   lists the doubtful materials once with the areas they appear in, which is
   how the guess gets checked against the whole game rather than one area. A
   prop's textures are
   capped at 512 px and a head's at 1024, and a run's decoding at a texel
   budget; past it the rest are decoded coarser rather than left grey. A
   prop is also drawn, and its maps decoded, only when the frame can
   actually see it: the props solid enough to hide what stands behind them
   (opaque, and not a hologram or a pane of glass) are rastered into a
   small depth grid each frame, and a prop the grid covers whole is hidden
   and costs nothing (`swtor_world::occlusion`, tested without a GPU). The
   viewer's log counts what the pass hides and times it — the pass's own
   cost each frame, smoothed, and every look that decoded a prop's maps —
   and it is off unless `OPENHERO_OCCLUSION=boxes` turns it on. While it is
   off, every prop is decoded as the area is built. `tor occlusion <area id>
   [--eye x,y,z] [--look x,y,z]` runs the same grid and the same selection
   headlessly and names every part the frame would hide and the structures
   that cover it, with the pass's time, so the pass is checked without a
   window. Its frame — the vertical view, the window's shape and the eye's
   height — is `play::camera`'s, which the viewer sets its camera from, so
   a report cannot describe a frame the run never draws. `--sweep` turns
   the look about the point a heading at a time, level and up and down as
   far as the camera can, and prints what each way hides, the worst frames
   with the structure hiding most in them, the props hidden from every way,
   and the pairs that look wrong: a structure under a third of the prop on
   both of its smaller sides which still covered it, an eighth of its bulk,
   which is the shape of a box standing in for something else. The counting
   is a `Tally`, plain enough to hand made-up frames in a test, with no
   install and no GPU, and the words a sweep prints are `report`'s: given
   the frames it took and the parts' names, boxes and distances, it returns
   the rows, the summary, the worst list and the suspects, which a test
   reads over made-up frames. The test is conservative — one cell all round, and a hand's width of depth
   — so where it cannot be sure, the prop draws.
   `tor materials <area id>` reports that same cost headlessly, texture by
   texture, before the viewer is opened at all: props at 512 and the heads
   each creature spawner resolves to at 1024, priced separately and summed,
   with spawners that reach no head named rather than skipped. It counts
   only the maps the viewer decodes — diffuse, gloss, and the rotation map,
   which is the normal map of every material that names one and the opacity
   of a tested or blended one — not every map a material names, and takes
   the spawners out of the room walk it already does rather than reading
   each room a second time. `--budget` projects what a run inside a texel
   budget would hold and how many maps it would coarsen (`dds::fit_size` is
   the same rule the decode uses, on header sizes alone; a run decodes in
   draw order, so which maps shrink is an estimate), and `--json` prints
   the numbers for a script or a patch diff. `tor spawners` and `tor
   coverage` answer the same question for placements and for what a
   spawner can do (head, conversation, voice). All of it reads the chain
   through `swtor_world` (`catalog`, `spawners`, `appearance`, `materials`,
   `areas`), the crate the viewer re-exports, so the reports and the run
   agree on what an area places and what it costs, and one creature-head
   walk names the same unresolved spawners in the viewer's log and in
   `tor`'s. The material resolution, the caps and the texel budget live
   there and are tested without a GPU: the library takes a `Files` source,
   so its tests read a map of synthetic `.mat` and `.dds` bytes. The rest
   of what used to be viewer code that needed no window moved out the same
   way — conversations, their camera, the walk and a shot's camera frame
   (`swtor_story::talk`), the options model (`input::options`), model and
   clip math (`swtor_world::models`), the orbit camera's pose and
   camera-relative movement (`play::camera`) and
   the practice arena (`sim::demo`) — so all of it is tested by
   `cargo test` without a display or a GPU; only the Bevy conversions and
   the drawing stay in the viewer. It can be walked: collision is
   `swtor_world::collision` — every placed model's triangles as the area's
   solid geometry, a capsule that steps up 0.45 m, stands on slopes up to
   45 degrees, slides along walls, falls with gravity and jumps, and a
   camera boom that pulls in to the first wall behind the character and
   turns first person when there is no room. `tor walk <area id> [--steps n]
   [--heading deg] [--stride m]` walks that collision from the area's
   arrival point without the viewer and prints where it ends up, so a floor
   missing under the arrival point or a wall that lets you through shows up
   as a number. The viewer's camera reads its frame back out of
   `play::camera::orbit`'s own answer rather than recomputing it, and only
   shortens the boom. Like the rest, it is maths over triangles tested
   without a window, on synthetic ones; how it feels,
   and whether SWTOR's own collision proxies differ from the drawn meshes,
   is [verify] against the game. Outdoor areas add terrain from `.hms`
   heightmaps (`swtor_world::terrain`).
2. **Animations**: the `.jba` reader is checked against real clips (all
   read, named, smooth), and skeletons' rest poses and inverse bind
   matrices are decoded (`gr2::Model::world_transforms`, checked on every
   bone of 24 real skeletons). Clips match skeletons by bone name (all
   102 of a humanoid clip's bones) and their translations are 1,000x the
   skeleton's unit. The clips' space is settled: a quarter turn about X
   from the skeleton's (`jba::SkeletonSpace`, `Jba::skeleton_pose_at`),
   checked on real clips. The viewer already plays the install's idle and
   walk clips on characters, creatures and droids, each with its own body
   and skeleton.
3. **The faithful combat model**: `sim::resolve` resolves attacks as SWTOR does with seeded
   rolls. The GOM reader gives each ability's cooldown, costs, range,
   animation and its damage and healing actions. The numbers an attack is
   made of are read from the install rather than written here.
   `swtor_combat_data::combat` reads `cbtStandardDamageInfo` and
   `cbtStandardHealingInfo` and reads them at the level an ability is
   trainable at — the second number of its `/22/7` name suffix, which the
   published formula list says is the game's own index, the character's
   level only for a skill-tree ability whose name carries no suffix.
   `swtor_prep::stats` turns a character's ratings into the sheet the
   formula takes: bonus damage is Mastery × 0.2 + Power × 0.23 + Force or
   tech power × 0.23, bonus healing the same at 0.14 and 0.17, and the
   curves of the 50 and 75 caps give accuracy, critical, surge, alacrity,
   defence, shield, absorb, health and armour. `sim::resolve` has the
   healing formula beside the damage one, and the sim's heal path uses it
   (`sim::Heal`): the ability's own numbers with the caster's bonus healing
   from the sheet, a critical on their chance adding their surge, never a
   miss or a shield, the caster healed when there is no reach and an ally
   when there is, never an enemy. `swtor_prep::combat` has
   alacrity shortening the global cooldown in tenth-of-a-second steps (the
   published 7.143%, 15.385% and 25% are exactly what that step implies),
   an over-time total split across its ticks so they add back up, and a
   healer's threat at half the healing, divided over the fight.
   One thing is a setting rather than a reading: which of a table's ten
   keys an attacker uses, because no field names it yet
   (`data/combat/standard_keys.txt`, `$OPENHERO_STANDARD_KEYS`). The probe
   is the point: `tor combat <ability>` prints every key's standard health
   at the level that ability trains at and the range each key comes to, so
   one tooltip settles the guess by eye.
   `tor ability --actions` prints every effect action a rank holds with its
   type and parameters, which is how a healing or over-time action's type
   is found and named in `fmt_swtor::gom::known::ActionKinds` (a type
   nothing names is claimed by neither, rather than guessed). Resources
   are pools that fill or drain over time and stack counters
   (`swtor_prep::combat::Pool`, `Stacks`), spent from the ability's own
   cost field. The sim's abilities are built from this data now:
   `swtor_combat_data::combat::definition` turns a record and its tables into a
   `sim::AbilityDef` — cooldown, cost, range, and direct damage or a heal's
   share and standard health — with the cast shape, global cooldown and
   interruptibility a `Shape` because no field names them, and the delivery
   (weapon, Force or tech) and damage type left as the definition's own
   defaults ([verify]). `tor combat <ability> --definition` prints the built
   `sim::AbilityDef` from a real record (`--json` too), field by field, so the
   builder is checked against one tooltip before a run. The encounter's
   arena is built: `swtor_combat_data::encounter` places the player and the
   encounter's combatants in a `sim::World` and builds every ability each one
   fights with from its own records and the install's tables (`Arena`,
   `Combatant`, `Choice`), with placement, hit points, stats and resource
   pools as data, tested on synthetic records. An ability two combatants
   build differently is refused rather than silently sharing one definition,
   because the sim keeps one per ability id. The arena now posts its enemies
   from an area's own spawners: `encounter::from_spawners` follows each
   creature spawner's rows to the `npc.` record they name (an encounter path
   through its slot first), stands the combatant at the spawner's anchor —
   the files' metres with y up, turned into the sim's centimetres with z up
   and +y forward, the same conversion the viewer makes — gives it an id and
   a brain home there, and numbers enemies from `FIRST_ENEMY`. A placeable is
   not a combatant; a spawner whose rows cannot be read, or whose record no
   profile names, is reported rather than guessed. The profile (hit points,
   stats, pool, abilities and their shapes) is still the encounter's plan,
   because no field names those yet ([verify]). `tor arena <area id>
   [--json]` prints the same postings headlessly — each spawner, its `npc.`
   record, its anchor in the sim's space, the player's arrival position and
   every room or spawner that could not be read — so both sides are checked
   against a real install before the viewer. Both sides now come from the install: `encounter::from_area` puts
   the player at the first point of the area's own arrival path (the files'
   10 m units with y up, in the sim's centimetres with z up and +y forward,
   the arrival's rotation still unused because units have no facing) and
   posts the enemies from the area's spawners; an area with no arrival point
   keeps the player where it was and says so. In the game, an enemy's level,
   hit points and ability list come from its own records
   (`arsenal::npc_fight`).

4. **The interface** (`viewer_hud`, `input::options`): one model built
   from the game each frame and one screen that draws it, so every later
   slice has somewhere to be read and clicked. The bars, the options
   screen, the dialogue wheel, the subtitles and the area picker are
   built. The program opens on the picker, and a picked area loads in the
   same window behind a loading screen that stays up until the area has
   been drawn. The frames, the cast bar, the buffs, the character sheet, the
   inventory, the journal and the map are now the game's own Flash HUD
   (`flash_hud`), which reads the same state. Element positions are data (anchor,
   offset, scale), never code, so importing a SWTOR interface layout stays
   a file (§5). Formatting and the model stay out of the drawing, as
   `viewer_hud::Model` already is, so the screen is tested without a window and
   only the widgets themselves need a display.

5. **Movement, animation and combat you can see.** This item gave the sim's
   events a body. Before it, an ability, a hit or a death only wrote a line to
   the viewer's log. It came in four parts, and the first part was groundwork
   for the other three. The parts below are the plan as it was written; what
   is built follows them.

   **Part 0: a survey of the install's clips.** Every later part depends on
   which clips the game has, so no clip is chosen from memory. `tor clips`
   sorts a body type's clips by kind. The kinds are movement, combat
   stance, weapon draw and sheathe, jump, turn in place, hit reaction,
   knockdown and get-up, death, and ability clips. The report also names
   each kind it found no clip for. `tor motions` is run on a real install,
   and the first motions in the motions file are bound from what it
   prints. The result is a table of which clip plays for each state, kept
   beside the motions file.

   What the survey found (12-01). `tor clips` is built
   (`swtor_world::clipset`). It finds a clip for every movement role in
   the plain stance and in every weapon's ready and combat stances on the
   male humanoid body type. The only gaps are parries for the four gun
   stances, and guns do not parry. The install also has humanoid side
   steps for running (`mv_run_left`, `mv_run_right`), 25 death clips and a
   pose for lying dead on the back or the front.

   The ability record's `animation` field is not how an ability picks its
   clip. No value of that field matches an action name. The real chain has
   three links, and `tor plays <ability>` prints it from the install:

   - The ability record names its effect scripts (`epp.…` records) by
     their full names.
   - Each effect script plays named actions. The caster's action sits in
     the first step, and the target's reaction sits in a step that one of
     the script's triggers starts. Only trigger 0 (the start) is
     understood. The other trigger numbers are the script's own and are
     not the clip event ids.
   - The humanoid action table (`/resources/anim/humanoid/am_humanoid.xml`,
     read by `fmt_swtor::aam`) turns an action name into a clip. It also
     gives the action's blend times and whether it is full body, locks
     movement or loops. About 6,100 of its 6,600 actions name their clip
     outright. The rest name a state in an animation network, or send an
     overlay request with an input (`OverlayActionType` = `Crit`). The
     networks are read now too (`fmt_swtor::mph_graph`).

   Each body type has a character spec, a small text file that starts
   `! Character Specification for <skeleton>`. It names the action table,
   the animation folder and four movement speeds (fast 0.84, medium 0.6,
   slow 0.15 and back 0.36 for humanoids, in units not yet known). The
   table's event list names event 12 `right_weapon_hit`, the moment a
   strike lands. The clips' event marks are in the `.mph` libraries.

   **Part 1: a character animation driver.** Character animation moves out
   of the viewer into one state machine in `swtor_physics`, so it is tested
   without a window. The driver has four layers. The movement layer plays
   idle, walking, running, jumping, falling and turning. The full-body
   action layer plays an ability, a hit reaction, a knockdown or a death,
   and it replaces the movement layer while it plays. The upper-body layer
   plays an instant ability over the legs while the character moves. The
   pose layer holds the weapon stance, with one set of clips for an empty
   hand and one set for each kind of weapon. The sim's events (used, hit,
   staggered and died) become requests to the driver, and the viewer only
   applies the pose the driver returns. The sim keeps owning a character's
   position. A clip that moves its root, such as a charge or a leap, has
   that movement taken out, and the sim moves the character instead, so
   the sim stays deterministic.

   **Part 2: movement.** The game's jump start, air and landing clips
   follow the capsule's state, and a walk off a ledge plays the falling
   clip. A character plays start and stop clips. It turns in place when
   the classic camera turns it while it stands still. Each walk and run
   clip's stride is measured, and the character's speed matches it so the
   feet do not slide, unless a game record gives the speed. While a weapon
   is drawn, the character uses the combat idle, walk and run clips.
   Drawing and sheathing the weapon play their own clips, and a lightsaber
   ignites as it is drawn. Enemies that the sim's brain moves use the same
   capsule collision and the same blend. A straight-line approach is enough
   for the first fights. A navigation mesh waits until an enemy is seen to
   get stuck. Foot placement on slopes and stairs comes last.

   **Part 3: visible combat.** Each ability plays the animation its own
   record names, through the motions file. A cast loops its clip while the
   cast bar fills, and a channel loops its clip for as long as it lasts.
   Damage lands on the clip's strike rather than on the button press. The
   game's own timing is looked for in the ability record before any number
   is chosen ([verify]). The target flinches on a hit, and it plays a parry
   or a dodge when it defends. A dying character plays the game's own death
   clip. A ranged attack
   fires a visible bolt from the weapon's muzzle point.

   **Where it stands.** All four parts are built, apart from the open points
   below. The driver is `swtor_physics::driver`, and the viewer side is
   `crates/viewer_bodies/src/driven.rs`. Humanoid bodies as well as creatures
   and droids run the driver (`attach_drivers`). A jump plays its take-off, air,
   fall and landing clips. A hard landing and a full-body attack hold the player
   still. A body that turns in place plays its turning clip. Feet are fitted to
   slopes and steps (`foot_ik_transforms_compiled` in `viewer_bodies`). Drawing
   the weapon swaps the legs to the combat stance's clips, and the body puts the
   weapon away six seconds after the fight's last event. Abilities play the
   clips their effect scripts ask for (`swtor_combat_data::actions`), and
   channelled abilities repeat their middle part for the channel length.

   Blows, shots and parries are timed by the clip event marks in the `.mph`
   libraries (event 12 is the weapon hit, event 7 is the gun firing). Practice
   foes are dressed as skinned bodies (`FOE_LOOKS_MELEE`, `FOE_LOOKS_RANGED`),
   and the enemies an area's spawners place fight, follow patrol paths and walk
   around obstacles. Effects from `.fxspec` and `.prt` files are drawn
   (`viewer_fx`), and so are blaster bolts (`fly_bolts`). Lightsaber blades
   ignite when drawn and extinguish when stowed, and the player's stays off in
   conversations. A defeated character plays its death clip. Only an enemy that
   the Dismemberment option cuts falls as a ragdoll.

   Still open:

   - The driver finds the start and stop clips for walking and running
     (`Role::StartRun` and the like in `swtor_world::clipset`), but it does not
     play them.
   - The ready stance (weapon out of combat) has its clips, but no body enters
     it.
   - Saber locks and paired kill blows are not built (the
     `cb_saber_lock_*` clips exist).

   Each part is checked without a window where it can be, through the
   driver's tests and `tor clips`. Where a part needs an eye, it is checked
   with headless screenshots and short clip captures. A fight that can be
   lost is slice 6, and it is not part of this item.

Done: the `.gr2` reader (checked on real skeletons and weapon models and
drawn in the viewer); the GOM reader (every object and field decoded).

Recorded for later: telegraphs (§4), the rest of the tactical style (§8),
enhanced character models (§9), importing SWTOR's interface layouts (§5),
a shared world state across characters (§10), consolidated abilities in the
action and KOTOR styles (§16), a Dragon Age-style companion screen (§18),
the mod layer's unfinished half — applying record overlays and `data/`
patches over the override folder (§6, `docs/MODS.md`), whose manifests, load
order, fingerprints and look files are read already.

## Vertical slices

Each slice is a small piece of the real game working end to end, faithful
to the original, built only as far as it needs. Re-cut from the earlier
KJK plan: KJK supplied levels, characters and conversations, so its slices
brought SWTOR data into KJK; here each slice also builds what draws it.

1. **Walk the Republic ship**: its area, rooms and materials, textured,
   and walkable (`swtor_main_area_playership_1.tor`).
2. **Meet the ship's droid**: placed by the stage origin worked out from
   its spawn and actor mark (`swtor_prep::camera`), its first conversation
   with SWTOR's own cameras, the dialogue wheel, voice from `.acb`/`.wem`
   and FaceFX lip sync. Until slice 3 builds the player character, an
   original mannequin stands in for the player: simple shapes on the
   game's own humanoid skeleton, playing real `.jba` clips. No named game
   character is used as a stand-in. Appearance lookup stays a general
   tool: an `npc.` record names a body type and an appearance (`npp.`),
   whose slots carry a model id; each body-part folder under
   `/resources/art/dynamic/` has an index mapping model ids to a base
   mesh, attachments and materials (in the `art_dynamic` archives).
   That lookup is one shared record, `fmt_swtor::appearance::Appearance`:
   a body type and its slots, whichever source they come from — an NPC's
   `npp.` spec, the player character's own choices (§9) or a restyle
   override (§17). `viewer::appearance` resolves an NPC's head slot to
   the install's own mesh and material, and the viewer puts it on the
   NPC at the skeleton's head joint; `cargo run -p viewer --example
   appearance_probe -- npc.…` prints what one NPC resolves to.
   The conversation itself reads: `tor cnv <name>` walks its nodes, links,
   speakers and lines (`--text` prints the lines from the player's
   install). The viewer finds it (`OPENHERO_CNV`) and picks its start
   node from the quest log (`sim::quests`), checked on the droid: its
   main node at its quest's step 11, a short line otherwise. It plays
   node to node with choices (`talk::Walk`; text only with
   `OPENHERO_CNV_TEXT=1`) and voices each node from the conversation's
   own bank, by the player's class (`OPENHERO_CLASS`). The ship droid is
   the protocol droid's conversation (`...republic.c2n2.c2n2`), fully
   voiced, the player's lines too (per class and gender, in the same
   bank). Face lip sync is read, evaluated and baked without a window:
   `fmt_swtor::facefx` reads the archives (an `.fxe` per conversation's
   lines, an `.fxa` per body type), evaluates the face graph and bakes
   each face bone's keys; a line now finds its own face (`face_anim_paths`
   from the conversation name, `actor_path` from the speaker's body type,
   and the animation by the resolved sound's name, the node's number or a
   voice entry, never by guessing — a sound's own name first, then the node
   as a whole field of the name, so node 3 cannot take node 13's, and a set
   where several still match is reported with their names rather than picked
   from), and `into_bones` keeps only the bones a head model actually has,
   naming the ones it lacks. `tor face <npc.… | head.gr2 | bundle.tor[:/path/inside.gr2]> [--actor body|.fxa|bundle.tor:/path]`
   reads a head's skeleton and prints its `fc_*` bones, its weighted vertices
   and the actor's bones it lacks, so whether a drawn head can be posed at all
   is settled on the game's own files with no window. Only a record needs the
   install: a loose `.gr2` and `.fxa`, or a copied `.tor` — one entry by its
   path inside it, or the whole bundle scanned for the models its entries hold
   (an entry over 64 MiB is skipped, and a `.tor` keeps hashes rather than
   names, so a scanned model is named by its hash) — are read from wherever
   they were handed over. A body type names an actor, not a head, so `tor face
   bmaf` prints the actor's own `fc_*` bones and says what to pass for a head,
   and so does an `.fxa` handed over on its own. The head
   is drawn skinned, on the body's skeleton, and its bones follow the bake.
   The camera films the conversation from its own data: each line's
   instruction cuts to a mark of the conversation's stage or pans to one
   over its seconds, and the stage is placed in the area by the player's
   own actor mark (`viewer::talk::stage`, `viewer::talk::Camera`).
   Placement comes from the KJK work.
3. **The player character**: body, head and armour assembled from parts
   (every slot through its own `art/dynamic` index, `tor outfit`;
   `OPENHERO_APPEARANCE`'s stand-in wears the result in its rest pose),
   animated with real `.jba` clips once the parts are skinned.
4. **One fight on the Esseles**: the faithful combat model with
   early-level abilities from the game's data, against one encounter. The
   exchange is this slice; the outcome is slice 6, so the two never count
   the same work.
5. **The interface**: every frame, bar and screen the player reads, drawn
   from the game's own state and tested without a window
   (`viewer_hud::Model`). It covers the player's and the target's health,
   the ability bars, a cast bar with its interrupt window, buffs and
   debuffs with their time left, the character sheet, the inventory, the
   journal and the map. Positions are data, so an imported SWTOR layout
   (§5) is a file. The bars, the options screen, the wheel, the subtitles
   and the area picker exist already; the slice is here because everything
   after it needs somewhere to be seen and clicked. The drawing itself
   comes from the game: `main_gfx_1.tor` holds 130 DDS pictures (2048 or
   1024 texels a side, DXT5) and 448 Scaleform movies that place them, and
   `tor ui` lists every one and draws them into a contact sheet, which is
   how each picture gets its name in `data/ui/`.
6. **One fight that ends**: the rest of slice 4's scope. Each combatant's
   hit points, level and ability list come from its own records instead of
   the encounter's plan, and the fight can be lost, with death and a way
   back. A fight you cannot lose has not been proved. An enemy's accuracy,
   defence and critical chance have no field in any record, so they stay
   the one standard set; the standard-damage key is settled against one
   tooltip (`tor combat <ability>`).
7. **A mission that advances**: the mission graph (`fmt_swtor::qst`, whose
   branches, steps and tasks are read, with each task's line, count and the
   records it names) joined to the rest of the world. A conversation takes
   a mission, a kill or an interaction ticks a step's task through the
   records the task names, the next conversation starts at the node the
   mission's state asks for, and the log moves to the next step when every
   task on it is done. The saved log is our own `quests.txt`, written with
   the game's own mission ids and task keys.
8. **Gear and the character sheet**: items read from the install and worn
   in slots, their ratings through `swtor_prep::stats` into the numbers a
   fight uses, and the sheet showing the result. Credits and one vendor
   follow, because a starting planet has both. The player's look then comes
   from what is worn rather than from a record forced by `OPENHERO_PLAYER`.
9. **The class's own abilities**: `chrAbilityPackage` and
   `ablPackageAbilitiesList` (the candidates in `docs/REFERENCES.md`)
   identified, so a character's abilities and the levels they train at come
   from its own records. Experience and level follow from them, and every
   advanced class fills its bars the way the Guardian's and the Vanguard's
   do. Each ability also plays its own animation and puts its own stun, slow
   and cost on its target.
10. **Two areas and the way between them**: the ship, a door, the Esseles,
    and the way back. An area changes without leaving the program, a
    mission step shows and hides spawners as the game does, and the save
    survives the trip. It is small on purpose, and it is the first time the
    game is a sequence of places rather than one area with a preset.
11. **The whole Esseles**, then **the Black Talon** for the Empire side:
    the first complete piece of authored content, played with a character
    that has its own level, gear and abilities.
12. **The starting planet**: one outdoor zone from its landing point
    through the first chain of class missions. Terrain tiles are read and
    drawn (`swtor_world::terrain`, `fmt_swtor::hms`). This slice also sets
    the draw distance and the prop budget. Carrick's 24,000 placements and 20 ms frame are the floor it
    has to beat.
13. **The content pipeline**: the breadth that separates one planet from
    the game. `tor quest --check` sweeps every mission and names what does
    not resolve, a per-planet report says which missions, conversations,
    spawners and voice lines are complete, and the reports diff between
    game patches. After this slice a planet is data and checking, not
    invention.
14. **Companions and groups**: a companion that follows, fights and wears
    gear, and the group side of combat the sim's threat and group-buff code
    already assumes. Companions are read from the install's own records and
    wear their dressed base look. The follower is built; what is missing is
    putting gear on it, and a party of several players.
15. **The rest of the game**: eight class stories across the planets, with
    the mod layer's unfinished half applied (§6, `docs/MODS.md`) so the
    community can carry content after the month runs out, and the co-op the
    deterministic sim was built for.

### Where each slice stands

[`STATUS.md`](STATUS.md) gives each slice one short line. What those lines leave out is
below, grouped by slice. The numbered work list above and
`docs/REFERENCES.md` hold the longer arguments.

**Walk the Republic ship.** Every `.gr2` model in a current install is
version 5.3, and `fmt_swtor::gr2` reads all 133,111 of them. Before the
reader handled 5.3, a current install loaded no geometry, no collision and
no heads at all. Version 4.3 is still read for the tests, and `tor scan`
runs the reader over every model. Collision now uses instanced two-level
acceleration alongside heightfield colliders for `.hms` terrain tiles. Parts
whose material name ends in `_hidden` are the game's collision proxies and
design blockouts. They are walked on but never drawn. Their placeholder texture
reads "Converting", and it covered the bridge's back wall while they were drawn.
Each room takes the light profile and colour cube its area names, the ship's
exposure is matched to a capture of the game, and skybox rooms load through
`skyscene_room`. The lighting and shader audit (`docs/LIGHTING-AUDIT.md`, merged
at `0767bbd`) fixed three room-lighting issues: space-windowed ship rooms no
longer fall into sunlit daylight mode when the sun is below the horizon, doorway
crossings keep interior lighting profiles through a 4.5-metre indoor margin, and
placed lamps plus `\engine\fxplaceable.fxp` lights are scoped by
`\engine\portal.p` room adjacency so lamps no longer bleed through bulkheads or
pop in and out. Lighting colours and movement capsule dimensions are verified
against the game. The holo console opens the game's own galaxy map, and the
ship's characters follow the mission step. Open: the dynamic `planet_vfx`
effects and the planet outside the ship's windows.

**Meet the ship's droid.** On the Jedi Knight's ship, 9 of the 40 NPCs
resolve to a real head. The ship demo's `face` check asks about Kira Carsen
rather than T7, who is a droid and has no head slot. C2-N2 resolves to his
own protocol-droid body. Most of the rest are droids, whose whole body is
one creature model with no head slot at all. The area places 55 stages,
among them all 9 Republic ship tour stages and 6 `pc_npccc_i_frame` stages.
`./openhero --demo-ship` plays the introduction, and its camera framings
were compared with a capture of the live game. The opening archway beat is
`ship_droid_intro:CAM2` at 17.6 degrees, C2-N2's medium shot on the stairs
is `CAM3` at 19.2 degrees, the over-the-shoulder player reaction is 21.0
degrees with the compact Jedi Knight wheel, the conference room tour cut is
`intercom_tour:CAM3` at 26.7 degrees, and Kira Carsen stands in the cockpit.
Auto-framed shots (`OVER_THE_SHOULDER`, `CLOSE_UP`, `MEDIUM` and `TWO_SHOT`)
follow BioWare's `cam.auto.2-0.over_the_shoulder` geometry. A line without a
choice advances on its own, and a silent cinematic beat advances the same
way. The compact dialogue wheel stays hidden until the last 0.85 seconds of
a choice line, and Space skips ahead to the reaction shot and the wheel. The
wheel shows the string table's own short paraphrases. `Fade to Black` and
`Fade from Black` run where the timeline asks for them, and
`CutsceneEvent::HologramMode` applies `HologramMaterial` with Fresnel glow,
scanlines and flicker while saving and restoring actor materials on exit. Room
lighting and the room's colour cubes follow the active cutscene camera, and
they snap rather than blend across a hard room cut in a multi-room tour. Timed
gestures come from each body type's own `.jba` clip folder, with 607
protocol-droid dialogue clips for C2-N2 and the humanoid folders for
everyone else. When the conversation closes, the actors return to where they
stood. Consecutive gestures crossfade instead of snapping back through the
idle, a queued clip waits for the active one to finish, a posture can layer
under a gesture, and the head turns smoothly to the speaker or the listener.
A camera pan eases within one node. Letterbox framing for unvoiced lines, the
eye shader on screen, keeping the player's lightsaber extinguished during
conversations, and companions' dressed looks are all done and verified.

**The player character.** The player wears either the character saved by the
character creator (`character.look`) or a record's whole look in an area,
skinned to its body type, and moves with that body type's idle, walk, run and
backward clips. The character creator supports body type, species, heads, skin
and hair colours, scars, cybernetics and face attachments. [`GAMEPLAY.md`](GAMEPLAY.md)
describes the blend between those clips and the side steps built from
the forward walk. The record's skin, hair and eye colours are read from the
colour tables beside the art indexes, and the hair and skirt are simulated as
cloth. Hair opacity has been verified against `HeroEngine_Shaders.expr.txt`,
142 garment dyes match the saturation fit in `docs/REFERENCES.md`, and `HairC`
now samples `DirectionMap` in `hair.wgsl` for strand-aligned highlights. Skin,
dye, hair and eye colours on screen are all verified.

**One fight on the Esseles.** The numbers, the formulas and the arena are
recorded above under the combat item, and a fight resolves between the
player and an area's own spawners. The combat visual effects pipeline
(`615e22c`) is now merged into `main`, rendering `.fxspec` and `.prt` particles,
depth-buffer soft particles, weapon trails, chained lightning arcs, ground
projectors, hit-flash lights and projectiles, alongside the dedicated lightsaber
blade shader (`2ecfab3`). Live area enemies everywhere are now wired to
`Brain::swtor` using `chrFactionPackagesPrototype` faction attitudes,
`npcAggroPackage` pull radii, and room encounter `aggro_group` packs. Open:
verify a live encounter inside the Esseles flashpoint area itself and verify
ability animations and combat visual effects in a window. The
fight's outcome belongs to slice 6 below.

**The interface.** `viewer_hud::Model` is built from the game each frame and the
screen draws it, so the bars, the casting enemy's name and the refusal
messages are tested without a window. The options screen reads and writes
profiles as text, the dialogue wheel has six bearings and a compact form,
and the subtitles have their own style settings.

The game's own Flash HUD now runs over the view by default (disable with
`OPENHERO_FLASH_HUD=0`). Its Scaleform program is called `ui_hud` and it loads
42 smaller movies. `flash_hud` serves each movie from
`/resources/gfx/gfx_production/`, cuts the regions it uses out of its
`bwa_uitexture_<n>.dds` sheets and converts it to a plain Flash file, answers
the program's calls for the 164 interface colours, the `str/gui` strings and the
number formats, then replays the GUI profile, which places every window. Ruffle,
trimmed in `third_party/ruffle`, plays it on a thread of its own. The `flash-hud`
merge (`a6df93d`) wired live 3D portraits, ability icons, bar hotkeys,
cooldowns, `GetsAbility` tooltips, class lines, levels, cast bars, the Character
Sheet (with equipment slots), the Inventory (with its 50-slot bag), the
Mission Log, the World Map, the Interface Layout Editor, menubar dropdowns, and
draggable, closeable secondary windows. When the HUD runs, the viewer's own
combat panels hide; conversations, menus and the area picker stay the viewer's
own.

Built since, and in need of a look in a window: buff and debuff trays (`as.GetsEffect`),
cast interrupt and cancel outcomes (`CBT_OUTCOME_INTERUPPTED` and
`CBT_OUTCOME_CANCELLED`), Target of Target, combat chat lines, ability
description token formatting (`ablDescriptionTokens`), 72 unlocked quickbar
slots with drag-and-drop swapping, Mission Log journal entries and
track/abandon/reset actions, Character Sheet stats and starter equipment,
real SWTOR area map textures, stretched tab-header text counter-scaling,
an on-disk SWF conversion cache, and idle frame skipping. The loot window, the
galaxy map, the taxi and elevator windows, mail, vendors, the mission reward
window and the revive window are the game's own too. SWTOR's own vector fonts load from
`/resources/gfx/fonts/swtor_fonts.gfx` into Ruffle's device-font table for the
Flash HUD, and `SWTOREuro` is encoded to TrueType in memory for Bevy's own UI
panels. On `main`'s native Bevy HUD (`viewer_hud`), live 3D face portraits
(`portrait.rs`), the player frame, the party and operations frames, and the
options window draw from the game's own pictures and GUI profile placement. If
the native Bevy HUD is kept as a full fallback alongside the Flash HUD, its
remaining windows are the target frame, cast bar, buff trays, character sheet,
inventory, journal and map.

OpenHero's own windows have their own designs.
[`docs/UI-PARTS.md`](UI-PARTS.md) works out drawing one from the interface's
own pictures, composed by Bevy's UI with no Scaleform player, and
[`docs/UI-SETTINGS.md`](UI-SETTINGS.md) is the first window on it. The
Wardrobe, the Save and Load windows, the map picker and the enemy spawner are
drawn this way, and mods can add windows. For adding an element to a window the
game already draws, [`docs/UI-MENUS.md`](UI-MENUS.md) works out the movie
writer, `fmt_swtor::swf`, because there the game's movie is the only statement
of where the parts sit.

**One fight that ends.** The standard damage and healing tables, a
character's bonus damage and healing, the alacrity tiers, damage over time,
threat and the healing formula are read and tested, and the arena posts an
area's spawners as combatants. Each enemy fights with the abilities its own
package gives it, in its priority order. Its numbers come from its own
record: the level the record names (`npcMaxLevel`), its rank from its
toughness, and its health from the install's standard table at that level
times the rank's measured share (`arsenal::npc_fight`). Its abilities' damage
is read at that level too, so a level 12 trooper hits as a level 12 trooper
and not as the practice level. A fight can be lost: a blow that
takes the player's last health ends the fight, the body plays its death
clip, and the game's own revive window opens. Its buttons work after five
seconds, and the window waits for the player's choice. Return to Medcenter
gives full health back. Field Revive raises the player where they fell, and
each further use within 15 minutes has a longer wait. Every enemy that had the
player targeted lets go (`sim::defeat`,
`crates/openhero/src/flash/death_window.rs`). The avoidance an
enemy rolls against is read as well. `cbtShieldPerLevel` holds, under both
shield stats and at every level, 5% for a melee attack and 5% for a ranged
one, and a shield that absorbs 15%, 18% or 20% of a shielded hit by tier
(`known::ShieldTable`). The same row holds the tech and Force chances, also
5%, so an enemy resists one attack in twenty of either kind. No NPC record
names a shield, so an enemy's shield chance stays nought. The client holds
no accuracy or critical chance for an NPC at all. The two fields whose names
suggest them (`cbtCritCount`, `cbtResistCount`) are carried by no object in
this install. A class record names four packages, and only the ability one
resolves to an object: the stats, attribute and pool packages are keys whose
data is not shipped. No bucket holds a record without a name, and the
client's name table does not know those keys, so nothing hides them. The
server owns those numbers.

The client does hold one rating table, `cbtStandardRatingInfo`, and it is now
read (`known::RatingTable`). It holds three lists of 418 numbers: a stat, a
bonus damage and a bonus healing. A step is one item rating. The gear the
install ships settles that: over item ratings 50 to 340 the average stat on
an armor piece of a given item rating matches the stat list at that step to
within about a quarter, and from item rating 300 upwards the two agree to
within 2%. The damage list is the same curve at 2.3 times the stat list and
the healing list at 3.4 times it, at every step. A rating of 100 buys 54 in a
stat, 124 in bonus damage and 184 in bonus healing; the last step, rating
418, buys 2150, 4945 and 7310.
The client's own rules for turning a rating into a stat are read too
(`known::DerivedStats`). `modDerivedStatMappingList` names, for each of 73
classes, which stats a rating feeds: 124 rows covering 56 rating-to-stat
pairs. `modDerivedStatModifiersList` holds each of the 17 rules as a row per
level 1 to 80, either a plain factor, such as Endurance giving fourteen
health at level 80, or a coefficient with a cap for a percentage stat. At
level 80 a shield rating of 431 reads 2.6% against a 50% cap.

The percentage is the one number in this slice that is not taken straight
from the client. Its shape follows the emulator that reads the same two
objects: `cap * (1 - (1 - 0.01/cap) ^ (rating / (level * coefficient)))`. The
cap and the coefficient come from the install; the form does not.

The form is checked against the numbers the community publishes for level
80. The install's caps match the published caps for every curve: 30% for
accuracy, critical chance, alacrity and defence, 50% for shield chance and
absorption, and 20% for the critical chance that Mastery adds. The install's
alacrity curve, a 30% cap at a divisor of 3.20, reads 7.5% at 2,173 rating,
which is the published pair to the decimal. One published pair disagrees:
2,694 accuracy rating is quoted as 110%, and this curve reads 9.0% there, so
the accuracy divisor is either not 3.20 in play or that figure carries a
bonus. The divisors the community gave for level 70 (2.015 for alacrity,
1.503 for critical chance, and so on) do not match this build's level-70
rows, which run from 0.78 to 1.25, so they describe an older ruleset and
cannot check this one.

The install also names its own stats, in `modStatData`: 472 dotted names
such as `stat.rtg.accuracy` (the accuracy rating) and
`stat.cbt.melee.glance_chance` (melee shield chance, where the game's
internal name for a shield is a glance). `known::StatNames` reads them, and
the sheet's curves are now the install's: `Curves::from_derived` takes a
class and a level, follows that class's row and falls back to the default
row under class 0, from which most of the ratings hang. A stat the install
feeds nowhere keeps the measured set's curve, and no rating feeds Surge in
this build because 7.0 removed surge rating.

Open: the standard-damage key, accuracy and critical chance, which an enemy
still takes from the one standard set, and the accuracy pair above.

**A mission that advances.** `fmt_swtor::qst` reads a mission's title,
level, flags, branches, steps and tasks. `swtor_story::quests` resolves each
task's line from `str.qst` and indexes both the record ids and the record
names a kill or an interaction ticks. `sim::quests` keeps the step and a
count per task in the world's own hash, so a save carries them as text. A
step moves on when every task on it is done, and a mission's last step in
its branch finishes it. The viewer ticks a task when a foe it names falls
or an NPC it names is spoken to, and the HUD log says what finished. A
conversation's start node follows the step, which the ship droid's quest
shows at step 11. `tor quest` prints a mission, lists missions by name or
title, names the tasks a record ticks, and walks a mission's kills into a
log without a window. The runner for the game's Hydra scripts
(`crates/viewer_area/src/hydra`) covers their triggers, conditions and
commands, and [`HYDRA-PARITY-SPEC.md`](HYDRA-PARITY-SPEC.md) lists each one.
Mission steps show and hide spawners and objects (`swtor_story::phases`),
rewards are chosen in the game's own reward window, and the Mission Log is the
game's own. Missions can fail, start bonus missions and reset daily or weekly.
Open: playing whole mission chains from start to end in the game.

**Gear and the character sheet.** `swtor_prep::stats` turns ratings into the
sheet the damage and healing formulas take, and the ratings now come from
item records. `data/combat/loadout.txt` names one item per slot,
`combat::read_loadout_from_install` walks the buckets once and decodes only
the items that file names, and each item's `itmEquipModStats` adds its
stats to the sheet's ratings. The catalog does not index the 131,000 item
names, so this is its own walk; it reads bucket entries only and costs
about three seconds. The shipped file starts with the install's own
damage-dealing gear at item rating 344, one real item for each of ten
slots, and that set reads 13,496 Endurance, 11,475 Mastery, 8,225 Power,
640 critical rating, 2,560 accuracy rating and 1,280 alacrity rating. At
level 80 the sheet reads 108.6% accuracy, 16.9% critical chance and 4.7%
alacrity from it, with defence and absorption still at their bases because
this set wears none. Only the `tor` reports use that file. The player wears items
from the bag (`crates/openhero/src/flash/inventory_ui.rs`), which give their
stats and armour and change the body's look, and
`swtor_combat_data::gear_rules` decides who may wear what. Credits, vendors,
repairs and buyback are built. Open: checking the sheet and the tooltips
against the live game.

**The class's own abilities.** All 8 classes and 16 advanced classes can be
chosen (`DISCIPLINES` and `OPENHERO_DISCIPLINE`), and an NPC's `apn.…` package
is read so each entry gives its ability record, the level it trains at, and
the enemy's priority and chance. An enemy works its package from the highest
priority and rolls each chance-gated special, and an enemy with no attack it
always uses falls back on `abl.flurry.npc.melee` or `abl.flurry.npc.ranged`. A
stun (action 6) and a slow (action 16 below 100%) last their effect's own
duration, a stun breaks a cast, and a boss ignores a stun but not a slow. The
Trooper's `ablEnergyCost` draws on a pool of 100 that refills by the steps and
rates in `data/combat/practice.txt`. Guards, absorbs, pulls, rests and heals
are read from effect actions as well. Each ability's effect records name the
scripts that play its actions, the humanoid action table turns most of them
into a clip, and a body plays the first clip its own animation folder holds
that fits its weapon. An ability whose clip comes in parts, such as Saber
Throw or Blade Barrage, repeats its middle part for the length of the channel.

Experience, levels and rested experience are built
(`crates/openhero/src/experience.rs`, `sim::progression`), and a new level
unlocks its abilities by itself. The Require Class Trainer option holds them
back instead, but talking to a trainer does not teach them yet. Open: the
trainers, the parts of stealth, cover and
resources that the combat plan lists as open
([`combat-parity-plan/README.md`](combat-parity-plan/README.md)), and checking
the animations of all 16 advanced classes in a window.

**Two areas and the way between them.** The area changes while the program runs
(`crates/viewer_area/src/area_switch.rs`), behind a loading screen. The way
there can be an area door, a shuttle with a list of stops, an elevator panel,
the ship's hangar, the galaxy map, a taxi or Quick Travel. The doors come from
the game's own scripts, and
[`AREA-TRANSITIONS-TRAVEL-DESIGN.md`](AREA-TRANSITIONS-TRAVEL-DESIGN.md#5-area-exits-as-built)
describes them. The save keeps the area and the place in it. Open: playing the
trip from the ship to the Esseles and back in the game.

**The whole Esseles, then the Black Talon.** Neither has been played through.
They sit on the ten slices above. Entering a flashpoint starts its mission
(`grant_entered_area_quests` in `swtor_story::quests`), and story mode raises
or lowers the character's level (`swtor_combat_data::level_sync`).

**The starting planet.** Outdoor areas such as Tython now load in 8 to 13
seconds and run at 52 to 60 frames per second on an RTX 3060 (`f6b5c3f` and
`4d88b3f`). `fmt_swtor::hms` reads Tython's 310 tiles and both codecs,
`viewer::terrain_hms` draws them with up to three `.emt` material layers and
coarser LOD meshes beyond 100 metres, and heightfield colliders make the ground
walkable. Outdoor rooms receive a daylight directional sun, skybox rooms,
dynamic distance fog, scrolling cloud lighting, backlit vegetation shaders, and
two-tier XZ prop and lazy NPC streaming. Spawners place the outdoor enemies,
patrols and neutral characters. Open: playing the starting planets' class
mission chains from start to end, and checking the draw distance and the prop
budget over a whole zone.

**The content pipeline.** `tor check` sweeps an install for patches,
unknown versions and mod problems, and `tor probe` writes a session's
headless checks to one folder with a status each. `tor quest --check` says for
every mission task whether it can be finished, `tor planet` reports on one
planet, and `tor diff` compares two saved reports of either. Open: running the
comparison by itself, since the repository's workflows do not use it.

**Companions and groups.** `swtor_story::companions` lists the install's own
companion records with their class and name, and each wears its dressed
base look in the viewer. A summoned companion follows, fights as a tank, a
healer or a damage dealer with the kit its record names
(`sim::companion_ai`, `crates/openhero/src/companions.rs`), takes gifts and
gains influence. Its frame, its window and its bar are the game's own. Open:
the player cannot put gear on a companion yet. The rules for it are read
(`swtor_story::companion_gear`), but only `tor companion --outfit` uses them.
A party of several players is not started. The data behind every companion
layer is in [`COMPANIONS.md`](COMPANIONS.md), and
[`COMPANION-IMPLEMENTATION-PLAN.md`](COMPANION-IMPLEMENTATION-PLAN.md) says
what was built from the plan.

**The rest of the game.** The single-player side of the mod layer works
([`MODS.md`](MODS.md)), except for record overlays and `data/` patches. Co-op
is not started, and the class stories beyond the starting planets have not been
played through.

Development checks use generic props and numbers; screenshots of game
content are never committed.
