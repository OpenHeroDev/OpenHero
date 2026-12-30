# Unit frames, cast bars, effect trays and nameplates in Bevy

**Status on 2026-12-30:** only the nameplates and the five cast bars move to Bevy for now, as a test of the look and the frame rate. The other windows in this document stay in Flash. [UNIT-FRAMES-TABLED.md](UNIT-FRAMES-TABLED.md) records everything known about them.

OpenHero draws the nameplates and the cast bars itself, in Rust and Bevy, instead of drawing their Flash movies. The same plan covers the unit frames and effect trays later. This document describes how SWTOR's own windows look and behave, and how the Rust version is put together. The goal is the same look and the same behaviour as in SWTOR.

The code is in `crates/openhero/src/flash/unit_frames/`. Each statement about SWTOR below was read from its interface movies, its interface profile or its client scripts. The section "Unknown and inferred" lists what was not.

## Design

1. **Artwork comes from the game's movies.** The kit reads the `.gfx` files from the player's own installation and turns them into clips. A clip has the pictures, positions, masks, blend modes, nine-slice grids, frame labels and timelines that the movie gives it. The kit runs no ActionScript. The behaviour that SWTOR's scripts add is written in Rust, and it works on the same clip names.
2. **Data comes from OpenHero's own state.** The frames read `flash::Feed` and the game state, not the movie. OpenHero keeps sending the same data to the Flash HUD, because the map, the quickbars, the character sheet and other Flash windows also read it.
3. **The Interface Editor stays in Flash.** The five old Flash cast bars stay loaded, but they are neither drawn nor clickable. The editor can therefore still select and move them, and the Bevy cast bars follow every option it changes, at once.
4. **Drawing order.** From back to front: nameplates, floating combat text, the cast bars of the other four units, the Flash HUD, the player's cast bar. SWTOR puts the player's cast bar above its other windows. It draws the other four cast bars over some of its windows, but here every Flash window covers them.
5. **The mouse.** The cast bars and nameplates never take the mouse. OpenHero still targets units in the world in its own way.
6. **Comparison switch.** `OPENHERO_FLASH_UNIT_FRAMES=1` draws the old Flash windows and nameplates instead of the Bevy ones. It is temporary. The Flash nameplate movie starts only with this switch. The scripts of the Flash cast bars run in both cases.

`OPENHERO_LOG_UNIT_FRAMES=1` writes every visible cast bar and nameplate to the log ten times a second.

## Windows

| Window | Size | Default anchor, x, y | Default scale | On by default |
| --- | --- | --- | --- | --- |
| `PlayerPortrait` | 444 x 136 | bottom centre, -245, -41 | 1 | yes |
| `TargetPortrait` | 444 x 136 | bottom centre, 245, -41 | 1 | yes |
| `FocusTarget` | 444 x 136 | top centre, 0, 66 | 0.8 | yes |
| `TargetOfTarget` | 218 x 70 | bottom centre, 580, -60 | 1 | no |
| `PartyFrame1` | 260 x 123 | bottom left, 0, -247.255403 | 1 | yes |
| `PartyFrame2` | 260 x 123 | left, 0, 95.448919 | 1 | yes |
| `PartyFrame3` | 260 x 123 | left, 0, -40.346758 | 1 | yes |
| `PartyTargetFrame1` | 218 x 70 | bottom left, 271.591356, -317.755403 | 0.75 | no |
| `PartyTargetFrame2` | 218 x 70 | left, 271.591356, 60.198919 | 0.75 | no |
| `PartyTargetFrame3` | 218 x 70 | left, 271.591356, -75.596758 | 0.75 | no |
| `Companion` | 395 x 115 | bottom left, 0, -0.369352 | 1 | yes |
| `RaidFrames` | set by its contents | left, -6.365422, 90.153242 | 1 | yes |
| `PlayerCastbar` | 262 x 30 | bottom centre, 0, -270 | 1 | yes |
| `TargetCastbar` | 262 x 30 | bottom centre, 500, -180 | 1 | yes |
| `TargetOfTargetCastbar` | 262 x 30 | bottom centre, 620, -130 | 0.6 | no |
| `FocusTargetCastbar` | 262 x 30 | top centre, 173, 145 | 0.9 | yes |
| `CompanionCastbar` | 262 x 30 | bottom left, 99.392789, -134.971537 | 1 | yes |
| `PlayerPositiveEffectTray` | 31 x 31 | bottom centre, -374.534286, -162.782857 | 1 | yes |
| `PlayerNegativeEffectTray` | 31 x 31 | bottom centre, -374.534286, -196.108571 | 1 | yes |

The defaults above are the values of the game's shipped profile. The code reads them from the player's installation and does not repeat them.

### Placement

The screen scale is the smaller of `min(width, 1920) / 1920` and `min(height, 1080) / 1080`, so it never goes above 1. The base scale is the screen scale times the global scale. A window is drawn at the base scale times its own `scale` option. Its offset is multiplied by the base scale only, not by its own `scale`. The anchor codes are 1 top left, 2 bottom left, 3 left, 4 top right, 5 bottom right, 6 right, 7 top centre, 8 bottom centre and 9 centre, and each one lines up the same point of the window and of the screen. The window is then pushed back inside the screen. Nothing is rounded.

### When windows are hidden

- Conversations, comlink calls, cinematic cameras and space combat hide every one of these windows.
- The galaxy map hides them all except the cast bars.
- The party and party target frames are shown only in a party. They are hidden while the player is alone, in an operation, or in a party that is shown as an operation.
- The target of target, focus and party target frames hide when they have no unit. The target frame stays and shows a radar picture, unless `ShowNoCharacter` is off.

## Player, target and focus target frame

The target frame is the mirror image of the other two. The player frame has no effect trays, because the player's effects have their own two windows.

- **Bars** change at once. They have no sliding animation, no delayed damage and no flash. The health bar's bright end piece shows only between 0% and 100%.
- **Resource bars.** Force, energy, heat and the ammunition types are smooth bars. Focus and rage are rows of 25 pixel notches. A heat bar shows how much heat has built up.
- **Regeneration arrows** show for the fast, moderate, slow and very slow speeds, and make the resource bar shorter.
- **Name** is in capital letters. **Class line** is the toughness word, the class and the distance, separated by bars.
- **Level colour** on the target and focus frames comes from the difference between the unit's level and the player's level.
- **Portrait state** is the first that applies: dead, in combat, friendly, hostile. The frame has no look of its own for neutral, stealthed or out of range units. An offline unit has a dimmed portrait.
- **Numbers** on the bars show only with `ShowInfoText`.

## Party, party target and target of target frame

- A party frame shows another member of the party, never the player. It has a small portrait and health bar for the member's companion.
- An out of range member's frame is drawn at 60%. An offline member's bars are hidden and the name is at 60%. A dead member's bars are hidden and the name is at 80%.
- Focus and rage notches are 22 pixels wide here. A full force, energy or heat bar pulses at its end, once every 1.5 seconds.

## Operations frames

Up to 6 groups of 4 members are shown, 3 groups per row by default. A cell is 13 pixels wider and 41 pixels taller than its health bar. Each cell shows at most 4 positive and 4 negative effects, sorted by duration and by whether they can be cleansed. Out of range is 60%, offline 30% and dead 60%. When the frames are unlocked in an operation, a member can be dragged to another place.

## Companion bar

The bar has a portrait, name, level, role, health bar, two effect trays, 7 ability slots, a summon button and a crew button. It shows no influence. While no companion is out, only the summon and crew buttons remain. While the companion is away, the summon button is disabled and the time left is shown.

## Cast bars

- A cast fills the bar, and a channel empties it. The text reads the time and the whole length, each with one decimal.
- A finished cast shows a glow and fades out over 800 ms.
- A cancelled, interrupted or missed cast shows its word, a red glow and a cross, and fades out over 1400 ms.
- A cast that stops for another reason before it is finished disappears at once.
- A hit that delays a cast moves only the fill and the numbers. SWTOR has no mark for latency and no special look for a cast that cannot be interrupted.

## Effect trays

An icon is 50 pixels times the tray's scale, and icons are 3 pixels apart. An icon has a dark sweep for the time left, a stack count, a coloured border when it can be cleansed or purged, and a tooltip. It has no number for the time left and does not blink. The trays can sort by time applied, whole duration or time left, and can put the player's own effects first. A right click on one of the player's or the companion's own positive effects removes it.

## Nameplates

- A plate stands at the character's nameplate point, projected onto the screen.
- Its depth is the distance along the direction the camera looks, not the straight distance. A plate nearer than the minimum distance or farther than the maximum distance is hidden. The target and the focus target ignore the distance limits.
- Its scale is `1 - depth / modifier`, kept between the minimum and maximum scale, times the screen scale.
- A plate behind a wall is hidden. SWTOR checks each plate at most every 0.25 seconds.
- Plates do not fade, and SWTOR does not sort them by distance.
- The health bar shows only for a damaged unit, unless the option to always show it is on or the unit is a target or focus target that is not friendly.
- Dead units have no plate unless they are the target or focus target. No plate shows during a conversation.
- SWTOR shows the player's own plate, and the health bar of friendly plates, by default.
- An enemy's plate is red (1, 0, 0), and a friendly character's plate is green (0, 1, 0). The class badge shows the combat style. `data.rs` holds the full tables.
- A plate shows no flair and no guild heraldry, because OpenHero has neither.
- The parts are stacked upwards in this order: cast bar, Resolve bar, health bar, name.

## Right-click menu

SWTOR's own Flash menu draws the menu, and OpenHero gives it the entries. The groups come in this order: group, character, guild, trade, further commands, report. Entries without a working feature in OpenHero are shown dimmed.

## Data that OpenHero does not have

The frames can draw the following states, but nothing in OpenHero sets them yet: online state, group leader, lieutenant, target marker, ready check, PvP flag, reward lock, group invitations and removal from a group. OpenHero also has no groups yet, so the party and operations frames stay empty in normal play. A planned switch, `OPENHERO_TEST_GROUP=<number of other members>`, would fill them with pretend members for testing. It is not written.

## Unknown and inferred

- How SWTOR picks a nameplate with the mouse was not found. OpenHero keeps its own way to target units in the world.
- One unit of SWTOR's world distance is taken as 10 metres. The range limit for group members is then about 31 metres.
- SWTOR has nameplate options that OpenHero lacks: separate options for other players, companions and pets, always showing the class badge or the Resolve bar, guild options and the hint for the next target. OpenHero has two options of its own. One hides the plates of units that are neither damaged nor in combat, and the other shows health bars only on damaged units.
- A plate's height comes from the resting skeleton. It does not follow poses or falls.
- A name that is too long for its cast bar is cut. Where SWTOR cuts it exactly was not confirmed.
- Nothing in OpenHero reports a missed cast yet, so that look never appears.
- The focus target's Resolve ring stays empty in SWTOR as far as the scripts show, because that frame is never told the threshold.
