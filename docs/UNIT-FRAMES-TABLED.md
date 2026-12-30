# Unit frames and effect trays, tabled

On 2026-12-30 the move of SWTOR's interface pieces from Flash to Bevy was cut down to the nameplates and the cast bars, as a test. This document records what is known about the other pieces, so that the work can resume without new research. [UNIT-FRAMES-SPEC.md](UNIT-FRAMES-SPEC.md) has the overview, the window list, the placement rule and the design.

These parts are tabled and stay in Flash:

- the player, target and focus target frames
- the target of target frame
- the party and party target frames
- the companion bar
- the operations frames
- the player's two effect trays, and the trays on the frames

No Rust code was finished for them. Nothing here was checked in a running game.

## Why it was tabled

The expected gain in frame rate is small. After the partial redraws of 2026-12-30, a typical HUD redraw costs the graphics card 0.05 to 0.25 ms. The estimate at 4K was 66 to 69 FPS with those fixes and about 71 FPS without any HUD. The stronger reasons to resume are the features in the next section.

## What does not work today

- **Clicks.** The frames send `cmdSetTarget`, `cmdContextMenu`, `cmdGroupInvite`, `cmdSuggestGroupInvite`, `cmdRaidRequestGroupMove` and `cmdCompanionSelect`. OpenHero has no handler for any of them.
- **Portrait tooltips.** `getsCharacterTooltipTitle`, `getsCharacterTooltipDescription`, `getsCharacterTooltipToughness` and `getsCharacterTooltipFlair` are all answered with `false`. The movie expects a string, a string, a number and a list.
- **States that OpenHero knows but does not send:** dead, in combat (for units other than the player), friendly or hostile, and in range. A dead target or party member is dropped instead of being shown as dead. The kind of cleansing that an effect allows is not sent either. Every friendly unit is sent with toughness 8.
- **States that OpenHero does not have:** online, group leader, lieutenant, target marker, ready check, PvP flag and timer, reward lock, group invitation, removal from a group, and a role for players.
- **Groups.** Only tests put a character in a party. The host always sends group mode 0, and the movie hides the party frames in that mode.
- **Companion.** Four of the seven ability slots are filled. The companion's effects, cast and resource are not sent.
- **Portraits** exist only for the player, the target and the companion.

### Probable faults in the current host

1. `updateCharacterCastTime` gets the new end minus the old end. The movie adds the number to a cast's elapsed time and takes it off a channel's time left, so both move the wrong way. A test in `sync.rs` expects the present sign.
2. `send_effects` sends `max(length, 1) / 1000` seconds. The movie reads 0 as permanent, so a permanent effect with length 0 would get 0.001 seconds.
3. Effects of the target of target, focus and party units go out through the `onChangedTargetEffect` calls. The owner is one of the arguments, so this may have no visible effect.
4. The nameplate host answers `getsColorData`, but the movie asks for `getsGUIColorTable`.

## Player, target and focus target frame

The movies are `bwaui_characterdisplaywindow` and `bwaui_characterdisplay`. The second one imports `bwaui_portrait`, `bwaui_bars`, `bwaui_effectstray`, `bwaui_textbox` and one symbol of `bwaui_lib_icons`. `bwaui_focusbar` is not used by any of these frames.

### Positions

The window is 444 by 136. The player and focus frames use the normal layout, and the target frame uses the mirrored one.

| Part | Normal | Mirrored |
| --- | --- | --- |
| Portrait | -5, 3 | 322, 3 |
| `mc_backgroundFrame` | 60, 39 | 385, 39, flipped |
| `mc_energyBackground` | 122, 91 | 323, 91, flipped |
| `mc_regen` | 426, 94 | 19, 94, flipped |
| `mc_energyBarMC` | 128, 95 | 317, 95, flipped |
| Health bar | 128, 80 | 317, 80, flipped |
| Health text | 134, 85, left | 310, 85, right |
| Health percentage | 426, 85, right | 16, 85, left |
| Resource text | 134, 100, left | 310, 100, right |
| Resource percentage for energy, heat and ammunition | 386, 100, right | 56, 100, left |
| Resource percentage for other styles | 426, 100, right | 16, 100, left |
| Name | 188, 40, left | 0, 40, right |
| Class line | 188, 56, left | 0, 56, right |
| Level frame | x 86 | x 262 |
| Level text in it | x 42, left | x 50, right |
| Positive tray | x 116, grows right | x 330, grows left |
| Negative tray | x 430, grows left | x 16, grows right |

The trays stand at y 40 and grow upwards. With `EffectsOnBottom` they stand at y 124 and grow downwards.

### Text

| Text | Size | Box |
| --- | --- | --- |
| Name | 14 | 256 x 18, shortened when too long |
| Class line | 12 | 256 x 18, shortened when too long |
| Level | 18 | 30 x 26 |
| Health and resource numbers | 10 | fitted to the text |

The name has its gender suffix (`^` and one letter) removed and is written in capital letters.

### Bars

- The health bar is 307 units wide. The resource bar is 307 units wide, or 267 while the regeneration arrows show.
- Both change at once. They have no sliding animation, delayed damage or flash. The bright end piece shows only above 0% and below 100%.
- Resource styles are 1 force, 2 focus, 3 rage, 4 energy, 5 heat and 6 to 9 ammunition. Styles 2 and 3 show one 25 unit notch for each full point. The others are smooth bars, and heat fills with `1 - resource / maximum`.
- The resource bar shows only when the resource is at least 0 and the maximum is above 0.
- Numbers show with `ShowInfoText`, and never for focus or rage. Heat shows `100 - resource`.
- The regeneration speeds are 4 fast, 3 moderate, 2 slow, 1 very slow and 5 none. Speeds 1 to 4 show the arrows.

### Class line

The line is the toughness word, the class and the distance, with ` | ` between them. The mirrored frame puts the distance first. The focus frame shows the class only. The words come from the game's string table `portraitbar`:

| Toughness | String | Colour |
| --- | --- | --- |
| 2 weak | 74 | white |
| 4 strong | 50 | white |
| 5 elite | 49 | hard |
| 6 raid boss | 73 | hard |
| 9 boss 2 | 68 | hard |
| 10 boss 3 | 71 | hard |
| 11 boss 4 | 72 | hard |
| 12 conqueror | 260 | white |
| Others | none | white |

### Level colour

On the target and focus frames, D is the unit's level minus the player's level-synced level P. The first rule that applies is used.

1. The colour is blue-grey when P is above the unit's level + 4 + P / 10, rounded down.
2. It is the alert colour when D is 5 or more.
3. It is the hard colour when D is 2 to 4.
4. It is the medium colour when D is -1 to 1.
5. It is the easy colour otherwise.

When a player's shown level differs from their real level, the level badge uses its raised or lowered picture.

### Portrait

- The state is the first that applies: dead, in combat, friendly, hostile. A dead unit's picture is drawn at 40%.
- An offline unit's picture is drawn at 60%, with the disconnected symbol.
- With no target, the frame shows the radar picture and hides the bars, the name and the level. `ShowNoCharacter` off hides the whole frame.
- Toughness pictures are `strong` for 4, `elite` for 5, `boss` for 6, 9, 10 and 11, and `conqueror` for 12.
- Target markers 1 to 8 are blaster, saber, shield, fire, reticule, lightning, star and gear.
- Roles 2, 3 and 4 are healer, tank and damage, shown with `ShowRole`.
- The PvP symbol is 1 Republic and 2 Empire.
- The Resolve ring turns 135 degrees from empty to full. During immunity it empties with the time left.
- The player's armour symbol is red for broken gear, and yellow at 20% or less. The weapon goes before the armour.

Positions inside the portrait:

| Part | Normal | Mirrored |
| --- | --- | --- |
| Flair | 125.25, 15, flipped | 3, 15 |
| Toughness | 125.25, -1, flipped | 3, -1 |
| PvP | 85.25, 96 | 3, 96 |
| Resolve frame | -8.5, 18.5 | 136.75, 18.5, flipped |
| Resolve ring | 5, 28 | 123.25, 28, flipped |
| Leader | -6, 34 | 134.25, 34, flipped |
| State picture | 9, 30 | 119.5, 30, flipped |
| Background | 0, 22 | 128.25, 22, flipped |
| Invite button | 37.5, 26, flipped | 91, 26 |

### Mouse

- A left click on the portrait targets the unit. The target frame ignores it.
- A right click opens the unit's menu.
- Hovering over the portrait shows the large tooltip with title, description, toughness and flair.
- Hovering over the health bar, the resource bar, the player's level, the role, the PvP symbol, the lock or the armour symbol shows a tooltip for that part.
- Nothing can be dragged.

### When the target changes

The effect trays are cleared and filled again. The old distance stays on the frame until the next distance arrives.

## Target of target and party target frame

The movie is `bwaui_targetoftarget`, and the window is 218 by 70. The mirrored layout is the default.

| Part | Mirrored | Normal |
| --- | --- | --- |
| Portrait | 210, -1 | 61, -1 |
| Background | 168, 20, flipped | 45, 20 |
| Health bar, 128 wide | 154, 47 | 58, 47.2, flipped |
| Health text | 148, 44, right | 60.5, 44, left |
| Health percentage | 29, 44, left | 182, 44, right |
| Level | 138, 24.5 | 73, 24.5 |
| Name | 6, 22, right | 104, 22, left |
| Positive tray | x 161, grows left | x 52, grows right |
| Negative tray | x 7, grows right | x 205, grows left |

The name has size 10 in a box of 104 by 20, the level has size 12 and the health text has size 7. Trays are 70 units wide at scale 0.25. They stand at y 20 and grow upwards. With `EffectsOnBottom` the positive tray stands at y 59 and the negative one at y 61, and both grow downwards. The frame shows no resource numbers. The mouse area of this frame is switched off in the scripts, so it probably takes no clicks in SWTOR.

## Party frame

The movie is `bwaui_party`, and the window is 260 by 123. Three frames show the other members in their order in the group, without the player.

| Part | Normal | Mirrored |
| --- | --- | --- |
| Portrait | 1, -10 | 175, -10 |
| Background | 0, 0 | 260, 0, flipped |
| Health bar, 60% wide | 88, 27 | 173, 27, flipped |
| Health text | 92, 24, left | 167, 24, right |
| Health percentage | 240, 24, right | 22, 24, left |
| Resource bar, 60% wide | 88, 38 | 173, 38, flipped |
| Resource text | 92, 35, left | 167, 35, right |
| Resource percentage | 240, 35, right | 22, 35, left |
| Companion portrait | 38, 38 | 217, 38, flipped |
| Level | 93.75, 46 | 166, 46 |
| Name | 129, 50, left | 103, 50, right |
| Positive tray | x 70, grows right | x 190, grows left |
| Negative tray | x 257, grows left | x 5, grows right |

- The name has size 14 in a box of 175 by 22 and shrinks to fit. The level has size 14 and the numbers have size 7.
- Bars are 262 units wide before the 60%. Focus and rage notches are 22 units wide.
- A full force, energy or heat bar pulses at its end. In a loop of 1500 ms, the end piece fades in for 750 ms, fades out for 250 ms and rests for 500 ms.
- A member who is out of range is drawn at 60%. The client calls a member in range within 3.1 world units, and checks each member every fifth frame.
- An offline member has no bars, and the name and background are at 60%.
- A dead member has no bars, and the name and background are at 80%.
- A member who is being removed is drawn at 60%, with the time left on the portrait.
- The ready check shows a ready symbol for statuses 4 and 5, and a not-ready symbol for 2 and 3.
- A left click targets the member, and a right click opens the menu. The small companion portrait targets the companion.

## Companion bar

The movie is `bwaui_companion`, and the window is 395 by 115.

- The health bar is 262 units wide. In the portrait part, the level stands at y 65, the health bar at y 68, the positive tray at y 50 and the negative tray at y 53. Each tray has 3 columns.
- The bar shows the name, level, role, health and effects. It does not show influence.
- It has seven ability slots with their own key names.
- The summon button calls `cmdSummonCompanion`. The crew button calls `cmdSetCrewSkillsWindowEnabled`.
- The whole bar hides when no companion can be summoned, and on the player's ship.
- While no companion is out, only the summon and crew buttons show. While the player is mounted, the portrait stays and the slots, bars and trays hide.
- While the companion sells items or does a crew mission, the summon button is disabled and the time left shows.
- A temporary change to a companion shows a timer button. Clicking it calls `cmdChangeActiveContact`.
- A group can block the companion. A lock then shows, and the summon button is disabled.
- Two conversation states show a symbol: the companion wants to talk in private (13), or on the ship (14).

## Operations frames

The movie is `bwaui_raid_window`. The first group stands at x = spacing and y = 24 + spacing. The background is 26 units wider and 20 units taller than the groups.

- Up to 6 groups of 4 members show, with `NumPerRow` groups in a row. Empty groups and empty places still take space.
- A cell is the health bar's width + 13 wide and its height + 41 tall. The name box is 10 units narrower than the cell.
- The health bar stands at 6, 29. The resource bar stands 3 units under it and is 4 units high.
- The health text is the number and the rounded percentage in brackets. It shows with `ShowHealth`.
- At most 4 positive and 4 negative effects show, from right to left, 5 units from the right side. The positive ones end at y 28, and the negative ones stand above them.
- Positive effects are sorted by duration. Negative ones are sorted by cleansable, then purgeable, then duration. Permanent effects come last. `ShowOnlyCleansableDebuffs` leaves out the others.
- The name is white, with a different colour for the player. The symbol is group finder leader, leader or lieutenant. The role shows only in a group finder group.
- An out of range member is drawn at 60%. An offline member has no bars, a name at 30% and the disconnected symbol. A dead member has no bars, a name at 60% and the dead symbol.
- When the frames are unlocked in an operation, dragging a member draws its cell at 30% and a copy at 60% under the mouse. Dropping it calls `cmdRaidRequestGroupMove` with the member, the group from 1 to 6 and the place from 1 to 4.
- The button of the window opens a menu with lock or unlock, and show or hide.

## Effect trays

- An icon is 50 units times the tray's scale. The next icon starts 3 units further. A row ends at the most columns or the greatest width, whichever comes first.
- The two player trays have a scale of 0.6 and 5 columns. The target and focus trays have a scale of 0.6 and a width of 170. The party trays have a scale of 0.35 and a width of 170.
- The sort orders are 0 time applied, 1 whole duration and 2 time left. Permanent effects come last in orders 1 and 2. The order is only worked out again when the tray changes.
- An effect of the player's own can be highlighted when its duration is not above the chosen limit: 15, 60, 300 or 3600 seconds, or no limit.
- On another player's effect, a cleansable one gets the border picture 10 and a purgeable one gets 4. The player's own effects get no such border. The border depends on whether the tray's owner is friendly.
- The stack count has size 24 and shows for any count above 0.
- The dark sweep's height is half the icon times the time left divided by the duration. It never becomes smaller than 2 units.
- The icon has no number for the time left and no blinking. The tooltip has the name, the count, the description and the time left.
- A right click calls `cmdRemoveEffect`. The game removes only a positive effect on the player or the companion that may be switched off.
- Hidden effects are never sent.

## Profile options of the tabled windows

Every window has `anchorAlignment`, `anchorXOffset`, `anchorYOffset`, `scale` (0.25 to 1.25), `alpha` (10 to 100) and `enabled`.

| Window | Further options, with the shipped value |
| --- | --- |
| `PlayerPortrait` | `FlipHorizontal` 0, `ShowInfoText` 0, `ShowRole` 1 |
| `TargetPortrait` | `FlipHorizontal` 1, `EffectsOnBottom` 0, `ShowNoCharacter` 1, `ShowInfoText` 0, `ShowRole` 1, `DebuffScale` 0.6, `BuffScale` 0.6, and the highlight and sort options |
| `FocusTarget` | `FlipHorizontal` 0, `ShowInfoText` 0, `DebuffScale` 0.6, `BuffScale` 0.6, and the highlight and sort options |
| `TargetOfTarget`, `PartyTargetFrame1` to `3` | `FlipHorizontal` 1, `ShowInfoText` 0, `EffectsOnBottom` 0, `ShowRole` 1, `DebuffScale` 0.25, `BuffScale` 0.25 |
| `PartyFrame1` to `3` | `FlipHorizontal` empty, `ShowInfoText` 0, `ShowRole` 1, `DebuffScale` 0.35, `BuffScale` 0.35 |
| `Companion` | none |
| `RaidFrames` | `NumPerRow` 3, `GroupsVisible` 6, `HealthWidth` 102, `HealthHeight` 4, `ShowHealth` 0, `DebuffScale` 0.22, `BuffScale` 0.22, `PartySpacing` 0, `ShowOnlyCleansableDebuffs` 0 |
| `PlayerPositiveEffectTray` | `TrayIconsScale` 0.6, `TrayMaxColumns` 5, `TrayExpandsVertical` 1, `TrayExpandsHorizontal` 1, `TraySortType` 0, `TrayShowPersonalHighlight` 0, `TrayPersonalHighlightMaxDuration` 300, `TrayShowPersonalEffectsFirst` 0 |
| `PlayerNegativeEffectTray` | the same, with `TrayExpandsHorizontal` 0 |

The highlight and sort options are `ShowPersonalHighlightBuffs` 0, `PersonalHighlightBuffsMaxDuration` 300, `ShowPersonalHighlightDebuffs` 0, `PersonalHighlightDebuffsMaxDuration` 300, `ShowPersonalBuffsFirst` 0, `BuffsSortType` 0, `ShowPersonalDebuffsFirst` 0 and `DebuffsSortType` 0.

## Right-click menu

The client builds one menu for a unit, whichever frame was clicked. An entry shows only when its condition is met.

1. **Group, for the player:** accept, decline, leave, flagship summon, group summon, convert to operation, open or close the group, ready check, ready, not ready, target marks.
2. **Group, for another unit:** make leader, promote or demote lieutenant, remove companion, remove, vote to remove, shuttle to instance, target marks, invite to operation, invite to group, suggest an invitation, request to join, cancel the invitation, challenge the group.
3. **Character, for the player:** PvP focus, content difficulty, inspect guild, loot discipline.
4. **Character, for the player's companion:** role (heal, tank, damage), dismiss or summon, sell junk.
5. **Character, for a friendly player:** inspect, inspect achievements, inspect guild, vote to remove from a warzone, follow, whisper, add or remove friend, add or remove ignore.
6. **Character, for another player who is not friendly:** inspect achievements.
7. **Guild:** invite, shuttle, officer note, member note, whisper, friend, ban. Rank entries were not fully read.
8. **Trade:** request or cancel.
9. **Further commands,** in a submenu: phase, stronghold (invite, ban, kick), crafting request, duel or surrender.
10. **Report,** in a submenu: spam, threat, harassment, legacy name, character name, guild name.

## Portrait pictures

SWTOR draws a portrait as a live 3D picture of 100 by 100 with a mask. The camera has a vertical field of view of 0.25, a distance of 3.0 and angles of -7 and 27 degrees, and stands at the model's portrait point. The target, focus and party target portraits are taken from the other side than the player, companion and party ones. The light is a rig of three lamps. With no character, the backdrop is the unknown target picture.

## How to resume

The work was planned as these parts. The drawing kit, the option store and the mechanism that hides a Flash window are written for the cast bars and nameplates, and the tabled parts can use them once that test has succeeded.

1. **Data:** every field in the lists above, with the additions to `flash::Feed`, `hud_bridge.rs` and `companion_ui.rs`.
2. **Kit additions:** the Resolve ring, the notched bar, the end pulse, and the flair with its vector shapes.
3. **Player, target and focus target frames** with the portrait.
4. **Party, party target and target of target frames.**
5. **Effect trays** with the effect icon.
6. **Operations frames.**
7. **Companion bar** with all seven slots.
8. **Mouse, menus and tooltips.** SWTOR's Flash menu can keep drawing the menu, with entries from OpenHero.
9. **Test group:** a developer switch that makes pretend members, because OpenHero has no groups.

Rules that the research settled:

- Keep sending the unit data to Flash. The map, quickbars, character sheet, galaxy map, holocom and conversation windows also read it.
- Do not hide the old windows with the profile's `enabled` option. The Interface Editor would then show them as switched off. Skip their drawing and their mouse areas instead.
- The whole Flash HUD is one picture. Bevy pieces can stand above all of it or below all of it. SWTOR's frames belong below its windows.
- The companion bar must move as a whole, because its ability slots are part of the same movie.
- `ui_inspect`, `ui_click`, `ui_hover` and `ui_drag` of the control bridge see only Flash pieces.
- Before the old portrait uploads are removed, check whether another window shows the same pictures.

## Not known

- the values of the colour table that the names in the scripts point to, although OpenHero can read that table
- the arithmetic of the four level colour limits that the game sends with the player's level
- the arguments of the companion slot and guild name calls
- the full guild menu, and the exact conditions of the phase and stronghold menus
- whether the operations window is visible before its option arrives
- the order in which the client sends its calls when several values change together
