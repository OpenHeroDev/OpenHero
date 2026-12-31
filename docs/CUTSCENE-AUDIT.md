# Every conversation in SWTOR, read against the cutscene code

`crates/swtor_world/examples/cnv_audit.rs` reads every `cnv.` object in the
install and checks each one against what `swtor_world::cutscene::Director` and
the viewer's conversation code assume. Run it with
`OPENHERO_GAME_DIR=<install> cargo run -p swtor_world --release --example cnv_audit`.

What it read: 10,537 conversations, 622,650 nodes, 97,931 link nodes, 685,064
links, 384,589 lines, and 1,372,225 timeline actions (223,492 of them named
something the director does not handle; 281,868 did before this branch). The notes in `docs/REFERENCES.md` say 17,081
conversation prototypes; this install holds 10,537, so that figure is stale.

## What the `cutscene-audit` branch fixes (merged into `main`)

> **Update (2026-12-06):** `cutscene-audit` has been merged into `main`. See [HANDOFF-CUTSCENES.md](HANDOFF-CUTSCENES.md) for the remaining timeline actions and live-install checks.

- `Move Camera To Mark` is a camera action now, and its pan length comes from
  `cameramoveduration` (or `camerarotateduration`). A `Set Camera` with
  `move=True` pans over the same keys. The unhandled action total falls from
  281,868 to 244,339.
- All eight class reference ids are mapped. The four Empire ids and their
  names were settled by pairing each node's own `Is Class` track condition with
  the one class reference its stream holds: 6,014 pairs agree, and no class
  name maps to two ids.
- `PLAYER 2`, `PLAYER 3` and `PLAYER 4` are named and resolve to
  `ActorTarget::Party`. Actions with an unnamed slot fall from 47,736 to
  40,456.
- A stage reference drops a `:mark` suffix when it is read, in the stage list,
  the stage field and stage-group marks. Stage references that do not read fall
  from 285 to 264.
- `Set Look At` accepts `DEFAULT` (off) and `PLAYER 1` (the player).
- The director loads every stage a camera instruction names, not only the ones
  the conversation's own lists hold.
- The viewer advances a line with no timeline when its voice finishes. When the
  install has no audio for the line, it advances after a two-second pause. This
  is not tried in game yet.
- `Set Posture Normal` clears the posture, and `Snap To Posture` applies a pose
  without a crossfade.
- `Equip Weapon` and `Hide Helmet` reach the viewer. The weapon pieces a look
  names in its `mainhand` and `offhand` slots follow the action. An `npc.`
  record's equipment list also names a melee item and a ranged item for each
  body type, and the viewer draws the mesh each one names in the right hand.
  The `face` slot is the
  helmet or mask, and the viewer puts those pieces on the head joint and hides
  them when a cutscene says so. A look with no `head` part keeps its helmet,
  because there is nothing underneath to show.

## 1. Nothing advances a line that has no timeline

172,540 of the 384,589 lines sit in nodes whose timeline list is empty. The
director gives such a node a duration of zero, so `node_finished()` never
returns true and the viewer's auto-advance block never runs. `speak()` plays the
voice line and stops, with no way to advance when the audio ends. The player has
to press Space after every one of those lines, and the camera stays on the last
cut while they do it.

This is the largest gap in the cutscene code. In the game a conversation moves
on when the current voice line finishes, so the viewer needs to advance on the
line's `AudioSink` finishing, or on the measured length of the decoded `.wem`,
when the node has no timed track.

## 2. Camera pans never happen

`Director::apply_action` knows `Move Camera`, `Pan Camera` and `Blend Camera`.
The install contains none of those three names. It contains 37,529 actions
named `Move Camera To Mark`, each with a `stage:mark` argument such as
`stg.exp.seasons.01.ep_12.scene_07b_satele_marr:CAM47`, and none of them
carries parameters.

The camera motion data lives in `Set Camera` instead. Of 365,334 `Set Camera`
actions, 359,624 have no parameters, and the rest carry blocks such as
`move=True;cameramoveduration=5.0;movetype=Linear;camerarotateduration=5.0;rotate=True;rotatetype=Linear;fovchange=False;camerafovduration=5.0;fovtype=Linear;overrideMovePercentage=False;overrideRotatePercentage=False;overrideFOVPercentage=False;`
or a shorter `overrideFOV=2;` / `overrideRotationY=-2;`.

So a pan needs two changes. Add `Move Camera To Mark` to the camera kinds, and
read the pan's length, easing and FOV change from the `cameramoveduration`,
`movetype`, `camerarotateduration`, `rotatetype`, `fovchange`,
`camerafovduration` and `override*` parameters. `Director::apply_action` looks
for `duration`, `pan`, `blend` or `time`, and none of those keys exist.

## 3. Half of the classes are unnamed

`cnv::parse_classes` maps four class predicate references, `0x926732e55b400065`
through `..._0068`. The install uses eight class ids, and the other four
(`..._0069` through `..._006c`) carry 423,596 references. A node whose
condition stream holds only an Empire class reference decodes to an empty class
list, and `Node::allows_class` returns true for an empty list, so every
Empire-gated branch reads as open to everybody.

The eight names that appear in track conditions are `bounty_hunter`,
`jedi_knight`, `jedi_wizard`, `sith_sorcerer`, `sith_warrior`, `smuggler`, `spy`
and `trooper`.

## 4. A second set of class references

Between 6,348 and 8,148 references each use `0x0f74c2d68f490065` through
`..._0070`, plus a few one-off ids. None of them appears in the four known
constants, so those conditions are dropped as well. It needs another pass to
work out what they name.

## 5. Faction and weapon conditions are treated as true

Track conditions also carry `Is Faction "empire"` and `Is Faction "republic"`
(264 in all) and `Is Weapon Type "melee"` and `Is Weapon Type "ranged"` (358).
`Timeline::matches` returns true for any condition kind it does not know, so
both faction tracks and both weapon tracks match, and `timeline_for` picks
whichever one comes first.

## 6. 248 actor slots have no name

47,736 actions target an actor slot that the conversation's cast map does not
name, across 248 distinct ids. `resolve_target` turns each into
`CastNpc("unknown:<id>")`, and the viewer's `find_target` returns None for a
name that starts with `unknown:`, so the action is dropped without a log line.

A line can also have a speaker the install has no record of. 54 conversations
have such lines, 694 in all. OpenHero finds out who says them in this order:

1. The conversation's cast list still holds the names of most missing records. A
   record's id is made from its name. It is the FNV-1a 64-bit hash of the name in
   upper case, with the top 16 bits folded into the lower 48 by an exclusive or,
   and with `0xe000` as the new top 16 bits. All 79,253 `npc.` and `plc.` records
   of the install fit this rule. A cast name whose id is the speaker's id
   therefore names the speaker. This names every missing speaker in 43 of the 54
   conversations (611 lines), among them all six on Oricon.
2. In 8 conversations (60 lines) one speaker is still without a name. That
   speaker is the main NPC, unless the main NPC also has lines under its own
   name. The face, the gestures, the camera and the subtitle all use the main
   NPC. This rule is an inference, as the game files do not say it.
3. In 3 conversations (23 lines) two or three speakers are still without a name.
   These are `doctor_dal_boral`, `convert_test` and Scorpio's conversation in
   `vo_holding`. Nobody says these lines for them. No mouth moves, the subtitle
   shows no name, and the log says that the speaker is missing. The camera keeps
   the shot it had. If there is no shot yet, it films the player.

A speaker named by the cast list still has no record, so OpenHero cannot build a
body for them. They are seen only when they are the main NPC or when the area has
an NPC of the same name.

Most of these conversations are leftovers. Only 15 of the 54 are named by an
NPC, a placeable or a script in the install's main data archive. None of the six
on Oricon is among them. The spawners in the area files were not searched.

The game does nearly the same. When a new line picks its own camera and the
speaker is not there, the game leaves the camera as it is. When a timeline
asks for an automatic shot of a missing speaker, the game uses the player as
the speaker. OpenHero keeps the shot in both cases, because the player is often
the listener as well, and a shot of the player facing themselves has no
direction to be filmed from.

Three of the 248 actor ids are `PLAYER 2`, `PLAYER 3` and `PLAYER 4`, with 2,729, 2,330
and 2,221 uses. The three known constants are FNV-1a 64-bit hashes of the slot
names: `PLAYER 1` gives `ACTOR_PLAYER`, `speaker` gives `ACTOR_SPEAKER`, and
`listener` gives `ACTOR_LISTENER`. The remaining 245 ids can be named the same
way once their slot names are known, and `PLAYER 2` to `PLAYER 4` should at
least reach the other members of a group conversation.

## 7. `Set Look At` values the reader misreads

`DEFAULT` appears 14,778 times, `PLAYER 1` 8,957 times, and `CC 1` 358 times.
`apply_action` compares against `PLAYER`, `PC` and `PC1`, so both of the common
ones fall through to a cast name that no spawner carries, and the head tracking
is cleared instead of aimed. `DEFAULT` most likely means off and `PLAYER 1` most
likely means the player.

## 8. `Set Posture Normal` does not stand a character up

`Normal` is the most common posture, at 13,203 actions. `gesture_clip_candidates`
turns it into a search for a clip named `normal`, which the animation lists do
not have, so the loader gives up and the character keeps the last posture.

The director now reads a posture argument into a `Posture` value. `Normal`
becomes `Posture::Normal`, which the viewer answers by clearing the posture and
fading the body back to its own pose over the snapshot. Any other name becomes
`Posture::Clip` and is looked up as before.

`Snap To Posture` (9,390 actions) is handled beside `Set Posture`, and its pose
applies at full weight with no crossfade, which is what its name says. The
`blendTime` parameter it sometimes carries is ignored. The argument counts for
both actions are in the audit report.

## 9. Stage names with a mark suffix

285 stage references do not read as stage objects. Examples are
`stg.alliance.old_wounds.scene_030_malgus:NPC62`,
`stg.exp.02.rishi.class.thera_markon`, `stg.alliance.alliance_1npc` and the
literal `UNKNOWN_STAGE`. The first two carry a `:mark` suffix in the stage
field, which the stage lookup should strip.

## 10. Camera cuts naming a stage the conversation never lists

1,370 camera instructions name a stage that is not in the conversation's own
stage lists, for example `cnv.daily_area.iokath.imperial.vendors.walker` filming
`stg.daily_area.iokath.imperial.vendors.monitor`. `Director::load` builds its
stages from `conversation.stages`, `conversation.stage` and the stage-group
marks only, so those cuts are dropped even though the catalog can find the
stage. The director should also load any stage a camera instruction names.

## 11. 5,077 camera marks the exact stage lacks

The largest single example is `stg.alliance.date_night.jk_kiracarsen:CAM13`,
used 10 times. That stage object exists and has no CAM13; the sibling
`stg.alliance.date_night.jk_kiracarsen_archway` has CAM13 and CAM14. Either the
data intends the archway, or the game resolves stage names by a wider rule than
this reader does. `catalog.stage` already falls back to a part match, but the
exact object wins first.

## 12. Node camera instructions read by shape are mostly noise

`cnv::camera_actions` picks up 35,477 instructions in 2,672 nodes, and the marks
it finds include `po_180`, `hyperspace_2`, `po_sit_3` and `shake_light_50`.
`looks_like_mark_name` accepts any name of two to twelve letters followed by one
to three digits, so posture, hyperspace and shake strings pass as marks. The
real camera marks among them are few, such as `CAM9`, `CAM5` and `CAM7`. Only
125 instructions carried a pan's seconds. This shape rule serves the fallback
path, and it mostly feeds that path junk.

## 13. Auto camera templates in stages do not set the framing

2,842 stages carry 12,207 `auto_cameras` entries, such as
`cam.auto.1-0.over_the_shoulder`, `cam.auto.1-5.medium_wide` and
`cam.auto.1-1.custom`. Each names the stage group it belongs to in its first
number. `auto_camera_shot` synthesizes every shot from actor positions instead,
so the game's own framing, and its per-group difference, is not used.

In the game, an automatic shot in a staged scene looks through the stage's own
cameras first. A camera fits when it has the shot's type and when its two marks
are the marks of the one speaking and the one listening. The game takes a random
one if several fit. The conversation camera table only serves when none fits.
OpenHero uses the camera table for every automatic shot.

This was counted for the 17,497 `auto.CLOSE_UP` actions that film the player,
from each line's stage and the player's mark:

| What the stage has for the shot | Actions |
| --- | --- |
| Only a `cam.auto.close_up` template | 14,651 |
| Only a camera placed by hand | 1,403 |
| Both | 567 |
| Neither, so the game uses the table | 55 |
| The player's mark is not known | 785 |
| The stage could not be read | 36 |

The game would therefore film most of these close-ups closer than OpenHero
does. The camera table's close-up shows about 43 cm of height at the player's
head. The `cam.auto.close_up` template stands 0.99 m away with a field of view
of 20 degrees, and shows about 35 cm. The stages hold 1,209 close-up cameras
placed by hand for a player mark. Half of them show less than 29 cm. 87 percent
are tighter than the table and 10 percent are looser. Only 48 of the 17,497
close-ups have hand-placed cameras that are all more than 10 percent looser.

OpenHero has not been changed to follow this, because players already find the
close-ups too tight. It is a decision for later.

The depth of field of an automatic shot does come from these templates. The
Conversation Depth of Field section of `CUTSCENE-SPEC.md` describes it.

### Shots of the one who listens

4,700 camera actions are named `reaction.CLOSE_UP`, `reaction.MEDIUM` or
`reaction.OVER_THE_SHOULDER`. The director used to ignore them, so the shot
before them stayed. Such a shot is of the one who listens. The game swaps the
two actors while it looks for one of the stage's own cameras. It does not swap
them for the camera table, so a stage without a fitting camera shows the one
speaking. The director now follows both rules, and takes the framing from the
camera table as it does for the other automatic shots. Of the 3,012 actions
whose stage and player mark could be followed, 2,966 have a fitting camera.

An automatic shot of an NPC who speaks to another NPC is now framed toward that
NPC. It was always framed toward the player before.

### Position overrides

4,312 camera actions carry `overridePositionX`, `overridePositionY` or
`overridePositionZ`. The game adds the numbers to the camera mark's own
position on the stage, before the stage is placed in the world. They are in the
stage's axes and in its units of ten metres. The director now does the same. On
an automatic shot it moves the camera along the axes of the active stage.

The game adds `overrideRotationX`, `Y` and `Z` to the camera mark's own angles.
The director turns the camera by them after its own turn instead. The two agree
for one angle at a time on a level camera, and differ a little otherwise.

## 14. Keyframe timestamps that are missing or negative

263,208 keyframes (29 percent) carry no timestamp, and 6 carry a negative one.
`Keyframe::time` becomes 0.0 for all of them, so they fire on the node's first
frame. `Set Camera` accounts for 145,571 of them and `Play Animation` for
66,659. Whether the game delays those actions is not known yet.

## 15. Fade arguments that are not numbers

`Fade to Black` and `Fade from Black` take `Instant` 5,938 times and decimal
strings for the rest, with `.5`, `IN`, `OUT` and `2` among them. `parse_fade_seconds`
falls back to 0.5 s for anything that is not `Instant` or a parseable float, and
`.5` is not parseable. Eleven fade actions also carry a `start` parameter that
the director ignores.

## 16. Hide Actor flags

2,438 `Hide Actor` actions carry `flag Some(true)` beside their argument, and one
carries a movement clip name in the argument
(`_conversation._standing.movement.enters.mv_walk_normal_enter_2`). The reader
looks only at the argument, so the flag is lost.

## 17. Actions nobody handles, in bulk

The largest unhandled names are `Play VFX` (50,086), `Move Camera To Mark`
(37,529), `Play SFX` (36,135), `Play SFX From Camera` (35,613), `Stop Character
VFX` (22,297), `Play Appearance` (17,092), `Set Dyn Piece Invisible` (16,918),
`Set Dyn Piece Visible` (10,353), `Play Camera Shake` (7,127), `Set Target`
(3,962), `Change Hologram Mode` (2,896), `Stop Looping Sound` (2,580), `Adjust
Auto Lighting` (2,464), `Play Targeted VFX` (2,375), `Start Looping Sound`
(2,181), `Enable Continuous Cameras` (2,129) and `Set Global Cloth Simulation`
(1,719).

`Set Dyn Piece Invisible` (16,918) hides parts of a dynamic set piece. `Set
Target` (3,962) settles who a speaker looks at without a `Set Look At`.

## 18. `Equip Weapon` and `Hide Helmet`

`Equip Weapon` appears 8,838 times. `NONE` is its most common argument and
empties the actor's hands. The rest name a slot such as `PRIMARY MELEE`,
`SECONDARY RANGED` or `RIGHT HAND`, a weapon kind such as `cbtType_lightsaber`
or `cbtType_rifle`, or a plain `true`/`false` (195 uses). Some actions carry a
`flag Some(true)` beside the argument, and 23 carry `freeze=true`. The
`freeze`, `speed`, `blendTime`, `start` and `end` parameters time an equip
animation, which the viewer does not play, so it ignores them.

`Hide Helmet` appears 2,619 times: `true` 2,573 times and `false` 46 times.
57 of them carry a `flag Some(true)`, and one carries `speed=0.5000`.

The director reads both actions into `CutsceneEvent::EquipWeapon` and
`CutsceneEvent::HideHelmet`, and applies them when a node is skipped as well
as when its keyframe is reached. The viewer shows or hides the pieces the
actor's look draws in its `mainhand` and `offhand` slots. A `mainhand` piece
hangs from the skeleton's `RightWeapon` bone and an `offhand` piece from
`LeftWeapon`.

The viewer now gives an NPC the gun its own record names. Every `npc.` record
carries an equipment list, one entry per body type. Each entry names a melee
item in field `0x40000009f5129c77` and a ranged item in `0x40000009f5129c79`.
The viewer picks the entry whose body type matches the look and reads the
ranged item's strings. Each string is tried as a model name under
`/resources/art/dynamic/weapon/model/`, with the `mtx_weapon_` prefix dropped,
dots turned into underscores, and the version's missing underscore put back.
The rifle item `itm.npc.rifle.mtx22.a01_v02` names
`mtx_weapon_rifle_mtx22_a01v02`, which finds
`rifle_mtx22_a01_v02.gr2`. The blaster item `itm.npc.blaster.low01.a01_v01`
names `blaster.low01.a01_v01`, which finds `blaster_low01_a01_v01.gr2`. The
mesh hangs from `RightWeapon`, and its own material gives it its textures.
The other field, `0x40000009f5129c77`, is the melee item, and the viewer reads
it the same way. Revan's `itm.npc.quest.revan.revans_lightsaber` names
`saber.high02.a01_v01`, which finds `saber_high02_a01_v01.gr2`, so a saber
user now holds the hilt. The game draws a saber's blade itself, and the viewer
does not draw the blade yet. No `_blade` model sits beside the hilt in the
install.

A record that names both weapons keeps the melee one in hand and the gun
holstered. `Equip Weapon` chooses between them by the name it carries:
`PRIMARY RANGED` and `cbtType_rifle` show the gun, and `PRIMARY MELEE`,
`cbtType_lightsaber` and the blade names show the melee weapon. A bare `true`
shows the melee weapon when the record gives one, and the gun otherwise. An
`itm.npc.unarmed` placeholder names no model, so an unarmed entry draws
nothing.

Every actor's weapon starts put away when a conversation opens. An actor that
is dressed while the conversation plays starts the same way. Only
`Equip Weapon` draws a weapon, and an actor that is dressed again keeps the
weapon the scene had drawn. The Sith Inquisitor's introduction has no
`Equip Weapon` on its path, so no lightsaber is lit in it.

The parts of a lightsaber's effect are drawn on their own and do not hang from
the actor. When a scene hides an actor or its weapon, the viewer therefore
removes the blade and stops its hum in the same frame. When the scene shows
the actor again and its weapon is still drawn, the whole blade is there at
once. The same rule holds outside conversations.

The models do not share a long axis. The rifle and blaster lie along their
local Y, and the saber and electrostaff along their local Z. The viewer
measures a melee model's span and turns a Z-long one a quarter turn about X,
so its blade points the way a gun's barrel does. A lightsaber's blade is built
by the game, not stored in the hilt. The viewer grows a one-metre emissive
cylinder from every `fx_saber` emitter in the hilt, so a dualsaber gets two
blades. The colour comes from the item's colour id in field
`0x400003d313ce5520`: red is 2, blue 3, orange 4, yellow 5, green 6 and purple
7. No named item in this install uses id 1, so it is taken as cyan. Revan's
saber is id 7, so its blade is purple.

The `face` slot is the helmet or mask a look wears. Its index holds 723
entries, with models named `face_gehelmet23…`, `face_bhhelmet38…`,
`face_trhelmet02…` and the like, and 383 attachment pieces such as visors
(1143862), goggles (1587721) and masks (3363346). The `head` slot is the face
underneath. The viewer puts an unweighted `face` piece on the skeleton's
`Head` joint instead of the body's origin, and remembers every `face` piece
on the body. `Hide Helmet true` hides those pieces, and `false` shows them
again. A look whose records hold a `face` slot but no `head` slot keeps its
helmet, because hiding it would leave no head at all. Some appearance records
come in a `_helmet` and a `_no_helmet` variant, and the equipment list an
`npc.` record carries names the one to use; the viewer reads one record, not
the pair.

## What the code gets right

The scan found no conversation that loops back on itself, no conversation
without a root, no node number used twice, no link that leads nowhere, no empty
track, no non-track item in a timeline, and no node with a line but no timeline
field at all. 320,885 of 322,590 speaker references name a game object, and the
class names in conditions use only the eight expected spellings.

## Where to start next

1. Name the remaining 245 actor slots. Their ids are FNV-1a hashes of the slot
   names, as the three known constants are, so the names are all that is
   missing.
2. Handle `Is Faction` and `Is Weapon Type` track conditions (622).
3. Check the 5,077 camera marks the named stage lacks (section 11), and the
   `looks_like_mark_name` rule the node camera reader uses (section 12).
4. Decide whether the automatic camera should use the stage's own cameras
   (section 13).
