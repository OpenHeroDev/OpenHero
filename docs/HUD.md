# The HUD, drawn from the game's own movies

The last section of `UI-PARTS.md` covers the generic window route. This file is
about the combat HUD, which the game builds from many small movies rather than
one.

The crosshair, the Interact key's marker, the block marks, the cover marker and the ability wheel are
OpenHero's own and are not part of SWTOR's combat HUD. The crosshair's pictures
come from the game's macrobinoculars view.
[`ACTION-CAMERA-DESIGN.md`](ACTION-CAMERA-DESIGN.md) describes all five.

## What the install says

Every HUD element is its own movie, and the big movie `ui_hud` places none of
them. `ui_hud` is at path hash `f33c0454b1805346`, and `tor gfx <that hash>
--layout` reports one movie with no cuts and no regions: its art and geometry
arrive through symbols that it loads from library movies at run time, so the
element positions live in the ActionScript and in the GUI profile, not in
static placement tags.

The movies that carry the art:

| Element | Movie | What it holds |
| --- | --- | --- |
| Bar art | `bwaui_bars` | 68 named regions across 20 atlases, no stage |
| Focus bar | `bwaui_focusbar` | one 337x98 cut at `598,538` on atlas 81 |
| Portraits | `bwaui_portrait` | 14 stage placements, the portrait window |
| Action bars | `bwaui_quickslots` | slot frames and key labels |
| Cast bar | `bwaui_castbar`, `bwaui_castbar_container` | the cast bar and its container |
| Experience | `bwaui_experiencebarswindow` | the experience bars |
| Menus and utilities | `bwaui_menubar`, `bwaui_utilitybar` | the menu bar and utility bar |

### Naming the atlases

The archive keys interface art by the hash of the path the game loads it by, so
`/resources/gfx/gfx_production/<name>` settles which picture a movie means.
`tor gfx --link` tries that path first and falls back to the size when it is
missing. Across all 448 movies, 130 of the 135 picture names now name one
picture each, where before only 1 did. The HUD's own atlases come out as:

- `bwa_uitexture_9.dds` is `cf6366d79f33fc1a`, named `bars.metal`, the bar frames.
- `bwa_uitexture_19.dds` holds `greenLabeled`, a 185x6 fill at `514,1011`.
- `bwa_uitexture_16.dds` holds `pvpRed` and `pvpPurple`, 262x10 fills at `299,1013` and `563,1013`.
- `bwa_uitexture_10.dds` holds `thickGreenBar`, 16x16 at `622,936`.
- `bwa_uitexture_61.dds` holds `restXp` 67x10 and `blue_segments_short` 148x6.
- `bwa_uitexture_54.dds` is `40beff5184097fe9`, named `hud.dial`.

Four picture names have neither a path in the archive nor a size only one
picture has, and one name matches two pictures. They are worth a look before
anything draws them.

### Where the elements sit

`/resources/gfx/profiles/default.xml` holds one node per HUD element, with
`anchorXOffset`, `anchorAlignment`, `anchorYOffset`, `scale`, `alpha` and
`enabled`. The player's frame is `PlayerPortrait`: anchor 8, offsets -245 and
-41, scale 1. Placement belongs to that file, so the native HUD reads it rather
than hard-coding positions.

### The profile, read

`tor ui --profile` reads that file and prints 172 elements. Each line gives the
element's name, its anchor code, its x and y offset, its scale, its alpha and
whether it is enabled.

The anchors the HUD needs are pinned by evidence where two elements are
symmetric about the centre:

- `PlayerPortrait` is anchor 8 at -245, -41, and `TargetPortrait` is anchor 8 at
  245, -41. So anchor 8 is the bottom centre of the screen, x runs right from
  the centre, and y runs up from the bottom edge.
- `ExperienceBars` is anchor 8 at 0, 0: flush with the bottom edge, under the
  player's frame.
- `QuickBar1` is anchor 8 at 0, -23, so the action bar's bottom sits 23 pixels
  above the screen's bottom.
- `CombatState` is anchor 8 at -2, -87, `TemporaryAbilityBar` at 0, -195 and
  `PlayerCastbar` at 0, -270.
- `PlayerPositiveEffectTray` is anchor 8 at -374.5, -162.8 and
  `PlayerNegativeEffectTray` at -374.5, -196.1, so the buffs sit left of the
  player's frame, above its bottom edge.

The codes are a nine-position compass, and the install's shipped profile, the
seven saved layouts on this machine and the reference screenshot all agree on
it:

| code | position | x counted from | y counted from |
| --- | --- | --- | --- |
| 1 | top left corner | the left edge, rightwards | the top edge, downwards |
| 2 | bottom left corner | the left edge, rightwards | the bottom edge, upwards |
| 3 | left edge | the left edge, rightwards | the middle |
| 4 | top right corner | the right edge, leftwards | the top edge, downwards |
| 5 | bottom right corner | the right edge, leftwards | the bottom edge, upwards |
| 6 | right edge | the right edge, leftwards | the middle |
| 7 | top centre | the middle, rightwards | the top edge, downwards |
| 8 | bottom centre | the middle, rightwards | the bottom edge, upwards |
| 9, and 0 | centre, and the element's own default | the middle | the middle |

A bottom-anchored element's y is written negative because it counts up from the
bottom edge: the player's frame reads -41, which puts its reference corner 41
pixels above the bottom.

The evidence is the same in three places. The shipped profile puts the two
frames at -245 and 245 on code 8, so 8 is the bottom centre. The saved layouts
settle the rest, because the client rewrites an element's code when it is
dragged to a new corner:

- The minimap changed from code 5 to code 4 when it was moved to the top right,
  and its y became 0. The mission tracker in the same layout reads 247.4, which
  is 247 pixels below the top edge, and the screenshot shows it under the
  minimap.
- The utility bar reads -0.6, -0.6 on code 5 in every one of the eight
  profiles, which is the bottom right corner, and the screenshot shows it
  tucked into that corner.
- The second, third and fourth action bars step out from the left edge at 0, 54
  and 108 on code 2, which is the bottom left. The third party frame sits at
  y -40.3 on code 3, and only a middle-height anchor keeps it on the screen:
  read as the top left it would land 40 pixels above it. The achievement
  tracker at -1.1, 27 on code 6 lands flush right just below the middle.

The names settle it on their own. `ui_hud` carries the game's `ALIGN_*`
constants in its constant pool, in the order they are declared, and they number
exactly nine: `ALIGN_LEFT_TOP`, `ALIGN_LEFT_BOTTOM`, `ALIGN_LEFT_CENTERED`,
`ALIGN_RIGHT_TOP`, `ALIGN_RIGHT_BOTTOM`, `ALIGN_RIGHT_CENTERED`,
`ALIGN_TOP_CENTERED`, `ALIGN_BOTTOM_CENTERED` and `ALIGN_CENTERED`. That is
codes 1 to 9 in that order, which is the table above.

`OPENHERO_PROFILE=<path>` reads a saved layout instead of the install's own, and
the report prints where each element lands on a 1920x1080 screen.

## Where the clips are placed

Not in the movies. `ui_hud`, the movie the HUD runs from, is a 6.6 megabyte
body with one frame, 1180 sprites, six `PlaceObject2` tags and 1177 exported
classes, and its own timeline places nothing at all: the layout report finds
no cut in it. What it holds is ActionScript, in 1177 `DoAction` and 1175
`DoInitAction` tags, and the assembly happens there.

The class names say what does it: `GUIProfileManager` with `m_anchorAlignment`,
`m_AnchorType` and `calculateAnchor`/`calculateAnchorOffset`, the
`WindowManagerAnchorTypes` and `ALIGN_*` constants, and a layout manager of
which `PartyFrameLayout`, `UnitFrame`, `getPartyFrames` and `BaseLayout` are
part. Every profile element name appears in the movie's strings, from
`PlayerPortrait` and `TargetPortrait` through `QuickBar1` to `QuickBar6`,
`RaidFrames`, `CompanionBar`, `TemporaryAbilityBar` and `utilityBar`, so the
code is driven by the same profile this reader reads.

`tor gfx <movie> --imports` lists what a movie borrows: the library, then the
name each clip is placed by. The layout report carries the same loans beside
the cuts, one line per library, so a movie's own cuts and the clips it borrows
read together. Across the install 313 of 448 movies borrow at least one clip. `ui_hud` borrows eight, and seven of them are interface parts
it uses itself: `contextBG`, `ContextMenu`, `ContextMenuLeaf` and
`ContextMenuLeafStyleToolTip` from `bwaui_treeview`, `PullDownGridView` and
`PullDownViewCell` from `bwaui_gridview`, `Nameplate` from
`bwaui_nameplate_component`, and `tooltipObject` from `bwaui_tooltip`.

The unit frame pieces come from the element movies instead, and `bwaui_party`
shows how: it imports `bwaui_bars` twice, as `health` and as `energyStyles`,
plus `bwaui_portrait` as `PortraitMC`, `bwaui_textBox` as `ConversionTextbox`
and `bwaui_effectstray` as `EffectsTray`. `bwaui_targetoftarget` borrows the
same four libraries, `bwaui_castbar` takes `cast` from `bwaui_bars`, and
`bwaui_player_effect_tray` takes only `EffectsTray`. The party movie names its
own parts `mc_bg`,
`mc_portrait`, `mc_portraitLoader`, `mc_health`, `mc_companion`,
`mc_playerHitBox`, `mc_companionHitBox` and `mc_treatment`, and carries the
state names `radar`, `friendly`, `combat`, `enemy_alive` and `target_dead`.

The import tags in this install are not laid out as Adobe's spec has them.
Each tag carries one clip, and writes two counted fields of one before the
clip's id and name; the spec writes no counted fields and puts the id after the
name. The reader tries the written layout first and falls back to the spec's
when the written one does not use up the tag.

So the sprite that goes where is chosen by the HUD's ActionScript, not by any
movie timeline, and the pieces it places are the named clips of the element
movies. Reading which clip goes where therefore means reading `PartyFrameLayout`
and `UnitFrame`, and that is a disassembly job rather than a lookup.

### The five names that did not link

None of them is art a HUD element draws, which is why the HUD's own artwork is
already complete:

- `bwa_uitexture_99.dds` (39x39), `bwa_uitexture_100.dds` and
  `bwa_uitexture_101.dds` (19x19) are asked for by
  `bwaui_library_components_src`, a 1200x1200 authoring source library.
- `bwa_uitexture_136.dds` (54x54) is asked for by `bwaui_slot_new`.
- `bwa_uitexture_103.dds` (128x128) matches 188 pictures and is asked for by
  `bwaui_overlay_gemini`, a 1920x1080 full-screen overlay.

## The player frame

The frame's place is the profile's, and its parts are the game's own cuts:

- The portrait sits inside the frame, and the viewer already draws the face.
- The health bar's fill is `greenLabeled`, 185x6 on atlas 19 at 514,1011.
- The resource bar's fill is the class colour: `pvpRed` or `pvpPurple` are
  262x10 on atlas 16, and `blue_segments_short` is on atlases 61 and 56.
- The portrait's ring is 151 by 144, `bwaui_portrait`'s sprite 44, cut from
  atlas 9 at 768,0. The 128 by 127 face disc that movie cuts from the class
  icons sits 5 pixels in and 7 down from the ring's corner.

The frame's own size is not in the profile, which places an element but does
not size it, so the HUD takes its numbers from the art the movies draw. The
ring is 151 by 144, the health fill is 185 wide with a 6 pixel gap, so the
frame is 342 by 144 profile pixels, and the profile's screen is 1920 by 1080.

### The frame as the viewer draws it

`crates/viewer_hud` reads `PlayerPortrait` out of the install's own profile at
start-up and keeps its anchor code and offsets in the art table. Anchor 8 is
the bottom centre, so the frame's middle stands 245 profile pixels left of the
screen's middle and its bottom edge sits 41 above the bottom.

The profile's pixels are 1920 by 1080 and the HUD lays itself out on a 1280 by
720 grid, which its `UiScale` then stretches to the window, so every profile
length is two thirds of its number on the layout's grid. At anchor 8 the
frame's point is 715 across and 1039 down, which puts the 228 pixel wide frame
362.7 pixels from the left edge and its bottom edge 27.3 above the bottom.

The four parts, as `data/ui/sprites.txt` now carries them:

| name | picture | cut | drawn as |
| --- | --- | --- | --- |
| `frame.portrait` | `bars.metal`, `cf6366d79f33fc1a` | 768,0 151x144 | the metal ring over the portrait disc |
| `bar.health` | atlas 19, `69508de17db06280` | 514,1011 185x6 | the health bar's fill |
| `bar.hueable` | atlas 8, `0a2f83a8cdced424` | 993,991 16x8 | the resource bar's fill, tinted |

The bars movie names both strips, and the second one settles how the class
colours the resource bar. `bwaui_as3_bars` builds every bar from `BWASimpleBar`,
which carries `m_color` and multiplies it onto its art with a `ColorTransform`,
and the strip it names for that is `hueable`. So the game draws one white
strip and paints the class colour on it, and the HUD does the same with the
resource's own blue. The class's exact fill is not read yet: `pvpRed`,
`pvpPurple` and `blue_segments_short` are the other colour-styled fills the
bars movie names, and which class takes which is decided by the unit frame's
action script.

The fill is drawn at the bar's full width and the fill node clips it, so a bar
that is half full shows the left half of the strip rather than a squashed
whole, which is the way a Scaleform bar shrinks.

What is still open, and what to check first:

- The plate behind the bars is not in any movie read so far. The frame draws
the ring and the two bars with their dark backing, and nothing wider.
- Which `energyStyles` clip the class resource takes is decided by the Action
  Script in `ui_hud` and is not read yet.
- The saved layout hides `PlayerPortrait`, so a HUD that followed the profile
  exactly would draw no player frame at all. This frame is drawn either way.
- Nothing here has been seen in a window. The place to compare is
  `OpenHero_Reference/UI References/default interface.png`, which is a
  reference and not a source.

## Order of work

1. Read `default.xml` into a table of element name to anchor, offset, scale,
   alpha and enabled, and into the viewer's model.
2. Player frame: portrait disc inside the frame art, health bar with the
   `greenLabeled` fill, the class resource bar in its own colour, the name and
   the level, at the profile's anchor and offset.
3. Action bars from `bwaui_quickslots`, with the key labels and cooldowns the
   viewer already tracks.
4. Target frame and cast bars.
5. Compare each element against the Ruffle HUD, which draws the real movie.

## What the live layout uses

The settings folder holds `he3000_<character>_PlayerGUIState.ini` for each
character, and its `GUI_Current_Profile` names the layout in force. For this
character that name is "Craigers Bancenth 3", so that file, and not the shipped
default, is the layout to match.

Twelve of its elements are switched off. Among them are `PlayerPortrait`,
`QuickBar1`, `QuickBar3` to `QuickBar6`, `TargetOfTarget` and its cast bar, and
the three party target frames. Two things follow for the HUD:

- `QuickBar2` takes `QuickBar1`'s place. It is the only action bar that is on,
  it sits on anchor 8 with y -22, which is where the first bar's -23 holds, and
  it is where this character's abilities are.
- Nothing replaces `PlayerPortrait`. The player's frame is hidden outright,
  and the operations frame is on at anchor 3, -6 and 90, so the player's health
  is read there.

A native HUD that matches the file would therefore draw no player frame, which
is the faithful reading and probably not what the viewer wants to show by
default. The element table needs its own switch for that, rather than trusting
the profile alone.

## The operations frame

The live layout reads the player's health from the operations frame, so its own
numbers matter. The profile keeps them on the element rather than in the six
fields that place it, and `tor ui --profile RaidFrames` prints them:

| field | value | what it says |
| --- | --- | --- |
| anchor | 3, -6, 90 | the top left corner, 6 pixels outside the edge, 90 down |
| NumPerRow | 3 | three members to a row |
| GroupsVisible | 6 | six groups, so eighteen members at once |
| HealthWidth, HealthHeight | 102, 4 | the health bar is a thin line, not a framed bar |
| ShowHealth | 0 | no health number, the bar alone |
| BuffScale, DebuffScale | 0.22 | buffs and debuffs at a fifth of their size |
| PartySpacing | 0 | the slots sit against each other |
| ShowOnlyCleansableDebuffs | 0 | every debuff is shown |

The movie that draws it is `bwaui_raid_window`, a 550x400 stage with 234 cuts.
Its slots step 100 pixels across, at stage x of 2, 102 and 202, and 30 pixels
down, at stage y of 1, 31, 61 and 91. There are 25 of them, so a 5 by 5 grid
covers every member this build can draw.

One slot is built from a 89x45 background cut from a 49x45 piece, a 84x16
health strip, a 46x19 name plate, 17x20 and 18x20 icon cuts, a 22x22 class
icon, a 62x34 role mark and 8x8 cells for the buffs and debuffs. The art comes
from atlases 3, 6, 7, 8, 17, 18, 19, 35, 54 and 79, each of which resolves by
its path.

One number does not fit yet: the profile's health bar is 102 wide, while the
slot's art is 89 wide and the pitch is 100. That reads as the bar spanning the
slot's pitch rather than its art, but it is unverified until the frame is drawn.

The single party frame is a different movie, `bwaui_party`, with a 256x86
background, a 189x72 bar and a 128x127 portrait cut. In the live layout
`PartyFrame1` sits at the bottom left with y -247, which is 247 pixels above the
bottom edge, with the role shown and buffs at 0.35.

## The single party frame

`bwaui_party` is a 550x400 stage with three cuts, each on its own atlas:

| piece | atlas | rect in the atlas | drawn on the stage |
| --- | --- | --- | --- |
| frame | 42, `logo.oldrepublic`, `acfc989ddc7bf7d4` | 436,937 256x86 | 0,0 at 256x86 |
| plate | 21, `keys.keypad`, `d49c0ddf219b11be` | 694,781 189x72 | 38,38 at 189x72 |
| portrait disc | 17, `icons.classes`, `2161dbded331373e` | 0,795 128x127 | 67,66 at 38x38 |

The frame piece is the party frame itself. It is 256 by 86, of which 248 by 77
is opaque, and it holds a round portrait disc at the left about 72 pixels
across and two recessed bar slots to its right. Measured from the art, the
upper slot runs from row 26 to row 33 and the lower from row 37 to row 44, each
8 pixels tall, both running out to x 246.

The three pieces are not one picture and they are not three states. The layout
report now names the sprite that places each cut, and the answer is that each
piece lives in a sprite of its own: the plate in sprite 7, the portrait disc in
sprite 18, the frame in sprite 25. The movie has one frame, 42 tags, no
exported names and no script at all, so it is a library of three layer clips
rather than a window that draws itself.

That also means the stage numbers in the report are positions inside each
sprite's own timeline, not on a common stage, and they must not be added
together. Laying the three out at those numbers is what produced a nonsense
picture; the mistake was the arithmetic, not the art.

`bwaui_raid_window` shows the same pattern more clearly: its slots are built
from ten layers, each in its own sprite placed once per slot, which is why
sprite 13, 18, 23, 27, 30, 33, 44, 66 and 7 all appear exactly 25 times, with
one more sprite placing something once.

So this movie cannot say whether the plate is a hover or an expanded state: it
has no code, no names and a single frame, and which clip the client shows, and
when, is decided outside it. What the file does settle is the frame itself,
its recesses and their measurements, plus the disc for a member with no
portrait. The plate is a 189 by 72 piece from the `keys.keypad` atlas, a
hexagonal plate with one slot, and it is not needed to draw the frame.

The recesses are only 8 pixels tall, so the bar fills have to be squeezed into
them: `greenLabeled` is 185 by 6 and the class-coloured fills on atlas 16 are
262 by 10, and both fit a slot of that height once scaled.

In the live layout `PartyFrame1` is at the bottom left with y -247, on anchor 2,
with the role shown, no information text and buffs at 0.35.

## The mission tracker

The tracker (`as.QuestTracker`, holding `MissionTracker` from
`bwaui_questtracker`) keeps a list of its own, apart from the Mission Log's
`MissionsDataProvider`, and needs two things the log does not:

- `onUpdateTrackedQuests`, with every tracked mission one after another:
  `questId, gmMappedId, resetTime, timeSpan, label, desc, parentId, showPlay,
  questType, questIconType, deIndex, deLevel, numTasks`, then for each task
  `slotIndex, current, max, displayType, trackingStr`
  (`MissionRenderer.parseTrackedMission`, `TaskRenderer.parseTrackedMissionTasks`).
  `onRemoveTrackedQuests` takes the ids that leave it.
  `questType` is a set of bits that `MathUtility.isBitSet(n, b)` reads as
  `n & (1 << (b - 1))`: bit 1 is a class mission, which with an episode or a
  story mission is drawn by the `Priority` renderer, its title purple.
  `displayType` 2 shows the line alone, 3 the line and `current/max`.
- The `GUI_TrackerQuestVisible` option. The list is shown only while it is on
  (`missionTracker.setVisible`), and options reach the HUD as
  `onChangedGUIOptions([key, value, ...])`. Characters' `PlayerGUIState.ini`
  files do not write it, so the client's own value, on, applies.

## The mission log

The log's Missions tab (L) reads a mission with
`getsQuestJournalDetails(missionId, ownerId)`
(`MissionsDataProvider.parseJournalDetails`): 21 fields, the tasks, then
the rewards as `MissionRewards.setAllRewardsFromParamList` reads them:
experience, credits, command points (each row shows only above 0), then each
item as `IconButtonIdItem.update` reads it (type 6, id, name, icon,
quantity, quality, container, timer, range) and whether it is one to choose
(`false` puts it under "Provided Rewards"). A quantity with no text shows no
number, which is how a weapon's icon is sent.

- The picture (`questImg`) is the mission's `qstMissionIcon`, a codex
  image's name (`cdx.location.tython.the_gnarls`); empty shows the log's
  default.
- The difficulty drop-down selects `getsScaledQuestDifficultyForMember - 1`:
  1 is STORY.
- Experience is `qstExperiencePrototype`'s amount for the mission's level
  times `qstExperienceMultiplierPrototype`'s factor for its `qstDifficulty`
  (4, normal, is 1.0). Attack of the Flesh Raiders gives 448 this way; the
  live game shows 1,125, so it adds a boost these tables do not hold.
- Credits are the row of `qstrewardscreditsData` the mission's
  `qstRewardsCredits` names, at its level, times the difficulty's factor in
  `qstrewardscreditsdifficultyscale`: 15 for Attack of the Flesh Raiders, as
  the live game shows.
- Items are the mission's list in `qstRewardsInfoPrototype`: each for some
  classes (or all), maybe behind a `cnd.` condition such as a discipline,
  and for a range of levels. A character with no discipline yet meets the
  `…_dps_only` conditions: the Jedi Knight gets the damage lightsaber and a
  medpac. An item's stack size is `0x4000_0002_ae77_3354`.
- The rewards box sizes its background and scroll bar by its icon rows'
  height. It is measured as Scaleform measures, leaving out the spare icon
  slots it hides; measured as Flash does, the slots grew a scroll bar SWTOR
  does not show. Measuring the whole HUD that way emptied the inventory
  grid, so only the box's three containers are measured so
  (`set_scaleform_visible_bounds_clips`).

A test script presses a window's key with `press:L` (or C, B, M).

## Mission markers over NPCs

SWTOR's overhead marker is an effect, not Flash: `bwaui_nameplates`' own
icon slot holds a cast's ability icon. The effects are
`art/fx/fxspec/worlddesign/quests/icon_overhead_*.fxspec`: `questavailable`,
`questcomplete`, `queststory`, `queststory_complete`, `questrepeatable`,
`questworldarc[_complete]`, `questonboard[_complete]` and
`questpvp_available`/`_complete`. Their layers are particles
(`art/fx/particles/quest_*.prt`) on the NPC's `nameplate` bone, drawn with
the greyscale-and-coloured pictures in `art/fx/texture/symbol/quest_icon_*.dds`
and tinted by each particle's `ParticleHueColors`; a package such as
`epp.exp.seasons.02.ep_01.utility.story_quest_complete_icon` plays one with
the NPC as caster and target both. The names carry neither "mission" nor
"marker", and the client's own code names none of them.

The game picks the effect from a table, `qstIconDetailsPrototype`, by two
things. The same table names the map's icon.

- The mission's kind comes from its category tags: story, repeatable,
  exploration, PvP, onboarding or world arc, checked in that order, and
  standard without one of them. A class mission is purple because of its story
  tag.
- The NPC's status comes from the conversation the NPC would open with. An NPC
  who ends or continues a held mission shows its "complete" icon, which has a
  green triangle. That one wins over an offer. An NPC who would give a mission
  shows its "available" icon. When the player is one to three levels below the
  mission's lowest level, the icon is grey and the map shows none. Further
  below, there is no icon at all.

An object, such as a mission board, shows only offers and grey icons.

The viewer draws those effects' pictures, square on to the camera above the
nameplate (`openhero::mission_markers`), and the map asks the same code for its
icon. An NPC carries the "complete" picture while a held mission's "speak to"
task names them, and the others by what their conversation offers
(`openhero::map_givers`). The effect itself now plays too (its layers
face the player's camera, keep emitting and take their hue), but the
viewer's bloom calibration multiplies a `FULLBASE_MEDIUM` particle about
four times (a 1.8 boost and a 2.25 gain), which turns its purple pale pink,
and its particles come out about two thirds of the picture's size.

## NPC nameplates

Bevy draws the nameplates. [UNIT-FRAMES-SPEC.md](UNIT-FRAMES-SPEC.md) describes
them.

## The minimap

The minimap is the `Map` window. It holds a round `MapContainer` that draws the
picture `img://rtt_minimap` (256 by 256 pixels) and places the map's icons on
top of it. The map itself does not turn. Only the player's arrow turns, from
`setPlayerRotationY`.

### Its picture

Each map page names a minimap rectangle of its own (`mapPageMiniMinCoord` and
`mapPageMiniMaxCoord`, in game units of 10 metres). The install covers that
rectangle with an even grid of minimap tiles, separate from the page's
world-map texture:

- A tile's path is `/resources/world/areas/<area id>/minimaps/<mapName>_<x>_<z>_r.dds`.
  `<x>` and `<z>` have two digits and count from `00`.
- `<x>` counts tiles along +x and `<z>` along +z, from the rectangle's
  minimum corner. Inside a tile, u follows +x and v follows +z, as on the
  page texture.
- Each tile is 256 by 256 pixels.
- A tile's size is the rectangle divided by the tile count. On Tython the
  overworld rectangle is 160 by 288 units under 5 by 9 tiles, so a tile is 32
  units (320 metres) and a pixel is 1.25 metres. Interiors use 16 units a
  tile, so a pixel is 0.625 metres. The overworld's world-map texture is 2.6
  metres a pixel.
- A page flagged `mapUseParentMinimaps` draws its parent page's tiles.

The layout was checked by comparing brightness between the tiles and the
world-map texture over the same ground, under every combination of tile
order and flip. The layout above scored highest on every page tried
(correlation 0.66 on `map_int_jedi_temple_floor01` and 0.56 on
`map_forge_knight`). `swtor_world`'s example `minimap_tiles_probe` prints
every page's rectangles and tiles, and runs the comparison with
`--orient <mapName>`.

OpenHero draws the minimap from the tiles where they lie and from the page's
world-map texture elsewhere. How far the game's minimap reaches at each zoom
is not in the game's data, so the range (40 metres from the centre to the
edge, divided by the zoom) is still an estimate.

### Its icons

- The game sends the icons with `onSetMiniMapNotes`. Each note has 12 fields
  followed by its quest ids. `MapContainer.addMapNote` attaches a `MapIcon`
  clip from `bwaui_map_container.swf` for each note.
- The container places its icons only once it has a world rectangle. It takes
  that rectangle only from `setMinimapBounds(minX, maxX, minZ, maxZ)`. The
  `onSetMiniMapBounds` invoke does not reach it after it has loaded.
- `MapContainer.updateIcons` calls `this.updateIconsRound()` every tick until
  the call returns `true`. That function is the host's `_root.updateIconsRound`.
- An icon outside the clip radius (95) is pinned to the rim (radius 100) as an
  arrow only while fewer than `GUI_MiniMapGutterIconLimit` icons are pinned.
  The container starts that limit at 0. OpenHero sends 10, which is an
  estimate.
- Hovering an icon asks `getsMapNoteData(noteId)`. `MapIcon` reads the answer
  as an array of title, description and timer. A quest area's radius comes
  with the note itself, not from this answer.
- Quest icons (`QuestNpcEnd`, `QuestNpcGrant`, `QuestArea` and their variants)
  are never hidden by a map filter. Service icons (taxis, vendors, trainers and
  the rest) hide when their kind's bit is off in the container's filter.

## Preferences on character select

The settings button of `bwaui_character_select` wakes the movie's own Preferences window. The host replaces its handler, `onReleasePreferences` of `as.CharacterSelect.ButtonBar`, each time that movie loads. The new handler closes the bar's two lists and calls `cmdOpenHeroMenubarSelect("preferences")`, which opens OpenHero's window. While that window is open on this screen, the movie gets no click, wheel or key.

A layout profile chosen there is kept until the in-game HUD starts, because character select has no layout of its own to show.

## Windows on a small screen

SWTOR draws an interface unit at `min(width / 1920, height / 1080)` pixels, and never at more than 1. That is 0.667 on a 1280 by 800 screen. At the player's normal interface scale, the host raises windows that the player opens and closes to 0.8 where they fit. These are the panel windows, such as the mission log, and the windows that `LayoutManager` lists as movable.

The host wraps `scaleWindow` of the edge, centre, and left or right window managers. After the movie's own function has run, the host gives the window a scale of its own with `setWindowScale`. That scale is `0.8 / shrink`, but no more than what keeps the window's measured size on the screen. `window_raise` holds the rule. On a 1280 by 800 screen, the mission log (985 units high) reaches 0.8 and the quick travel window (1080 units high) reaches 0.74. A display scale above 1 counts as part of the shrink, because it already enlarges the text.

The profile's `GlobalScale` stays as the player set it. Raising it to give 0.8 for the whole HUD would leave a 1280 by 800 screen 1600 units of width, and the default place of the target's cast bar would then reach into the minimap. The galaxy map, the macrobinoculars and SWTOR's own Preferences window work out their size from the screen, so they are left alone. The list of an open drop-down is drawn at the interface scale, so it is slightly smaller than the raised window it belongs to.

## The size of a window

The player can size all windows with Window Scale in Preferences, and single windows with the bar beside each window's close button (`size_bar.rs`). Those bars are hidden by default and appear only while Show Window Size Bars is enabled in Preferences. A window keeps any size it was given even after the bars are turned off again. A size is in percent of the size that SWTOR draws the window at on a screen of 1920 by 1080, where one interface unit takes one pixel. `window_sizes.txt` in the settings folder keeps the sizes of single windows, by OpenHero's id for its own windows and by SWTOR's name for the others, such as `LogWindow`. The Escape menu has no bar and always has the size of all windows.

The windows that SWTOR draws get their size in the same wrapped `scaleWindow` (`window_sizes.rs` in Ruffle's core). The host does not know beforehand how many pixels a unit takes, because the clips around a window can scale it too. It measures the window on the screen after it has been laid out. If the size is not the wanted one, the host has the window laid out again with the measured value, three times at most. The log then says "wanted … pixels for a unit and has …".

At each tick with an open window, `sized_windows` tells the host where the close buttons are, so that the bar follows a window that is dragged. It looks for `btnClose` in the window's frame and its content first, and then for a clip with "close" in its name. A window without a close button has no bar. The galaxy map, the macrobinoculars and SWTOR's own Preferences window have none either.

## Interface sounds

Every interface movie plays its sounds through one shared class, `as.UI.Utility.GUISoundEvents`. That class maps 162 constants, such as `GUI_INTERFACE_SOUND_BUTTONCLICK`, to Wwise event names, such as `play_gui_interface_buttonclick`. A component asks for a sound with `playSound`, `dispatchSound`, `dispatchEventAndSound`, `m_openSoundId` or `m_closeSoundId`. All of these end in one call, `ExternalInterface.call("cmdPlaySound", eventName)`.

The host answers that call in four steps.

1. The command goes through the HUD thread to the host, like every other `cmd*` command. The host queues the event name.
2. Each frame, the host looks the name up in the sound banks. The first time an event plays, its sound files are decoded on a worker thread, and later plays use the decoded files. Ten common events are decoded when the banks finish loading, so the first click is not late.
3. Each layer of the event plays one randomly chosen variant, in stereo, at the interface volume. Layers honour their bank delay, fade-in time, repeat count (`Once`, `Times`, or `Forever`), and gap mode (`BackToBack`, `StartToStart`, or `AfterEnd`). The `interface_volume` setting in `music.txt` sets that volume, and its default is 0.5.
4. A `Stop_*` event (or any event with stop actions) matches active voices and layer drivers by their bank object path, either despawning them or fading them out over the action's fade-out time.
5. The host drops a repeat of the same event that comes less than 60 milliseconds after the last one. It plays at most 8 interface sounds at once. It drops a request that waited more than 1.5 seconds for the banks. These three numbers are our own choices.

Any crate can request an interface sound through `viewer::ui_sound::request`. OpenHero's own panels (the menubar settings buttons, the Character Sheet buttons, and the setup screen buttons) ask for `play_gui_interface_buttonclick` when pressed, and the conversation wheel plays `play_gui_interface_rollover` on hover and `play_gui_interface_buttonrelease` when a reply is clicked. Native game-event triggers also request `play_gui_interface_questgranted`, `play_gui_interface_questupdated`, `play_gui_interface_questcomplete`, `play_gui_interface_questabandoned`, `play_gui_interface_vendor_purchaseitem`, `play_gui_interface_vendor_sellitem`, and `play_gui_interface_taxidiscovery`. The host reads the sound banks when the program starts, so the character select screen has sounds before any area loads.

Limits of the current version:

- A switch container in a bank plays only its first branch.
- Three `GUI_ConfirmAmplifier*` constants in `GUISoundEvents` are not present in the sound banks.
- Level-up has no matching `play_gui_*levelup` event in the loaded sound banks (`Play_gui_state_levelup_guild_achievement` is for guild achievements).

The full list of the 162 table entries, with the events that do not resolve, is in `docs/census/ui-sound-events.txt`.

## The mouse wheel

Scaleform tells the movies' `Mouse` listeners two things when the wheel turns: how far it turned, and the path of the topmost clip under the pointer. The game's `MouseManager.onMouseWheel` finds the list or map to scroll by that path, so nothing scrolls without it. The vendored Ruffle passes both.

The character creator zooms the same way. The wheel over the character asks for the close camera or the far one (`ccsZoomIn`, `ccsZoomOut`), and so does the zoom button. The close camera is the stage's own close-up mark.
