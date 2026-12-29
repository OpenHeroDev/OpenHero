# How combat and movement work

The rules behind the viewer: where abilities come from, how enemies choose
them, and how the player moves. The controls are in the
[player guide](PLAYER-GUIDE.md#controls).

## Combat

The practice arena is a small test room with you (blue) and six enemies (red)
that come back five seconds after they fall. The self-playing tour (`--demo`)
uses it. OpenHero also falls back to it when an area cannot be loaded.

It starts in SWTOR's own style: classic camera, tab targeting, abilities on
the bars, no block or dodge.

**Loadouts.** In an area, the player fights with a class's real abilities,
read from the install. All 8 base classes and 16 advanced classes are supported,
with four example loadouts shown in the table below:

| Loadout | Fights as | Starting weapon | Basic attack | Interrupt | Resource |
|---|---|---|---|---|---|
| Jedi Knight | Guardian | training blade | Strike | Force Kick | Focus, built by attacks |
| Trooper | Vanguard | rifle | Hammer Shot | Riot Strike | Energy Cells |
| Sith Warrior | Juggernaut | training blade | Assault | Disruption | Rage, built by attacks |
| Bounty Hunter | Powertech | blaster pistol | Rapid Shots | Quell | Heat, built by abilities |

The starting weapon is the one the game's data gives a new character of that
combat style. The player holds it until they equip another one. Each loadout
names only its class, its advanced class and its weapon. The
packages come from the install's names: `apc.<class>.base`,
`apc.<class>.<advanced>.base`, and one package per discipline. The viewer
logs any discipline the options screen offers that the install lacks, or
the other way round. The bar holds up to 11 attacks with the interrupt after
them. Switch loadouts under Class Loadout on the Testing page of Preferences; the bar, the resource and
the weapon change at once.

**Energy, Energy Cells and Heat.** Each ability's cost is the one its own
record carries, and the sim refuses an ability the pool cannot pay for.
Energy and Energy Cells hold 100 points and come back faster the more is
left. With the practice settings the pool returns 5 points a second at 60 or
more, 3 at 40 or more, 2 at 20 or more, and 1 below that. Heat works the
other way round. It starts at 0, each ability adds its cost, and an ability
that would take it past 100 is refused. Heat cools at the same four rates,
and it cools fastest when it is low. The steps and rates are settings in
`data/combat/practice.txt`.

**Enemies choose by priority and chance.** An enemy reads its ability
package, and the package gives each ability a priority and a chance to be
used. The enemy works down the list from the highest priority and uses the
first ability that is ready, in range and off cooldown. Within one priority
the chance-gated specials come before the sure attacks, so a basic attack
never starves them. A chance below 100% is rolled each time that ability
could be used, and a failed roll passes to the next ability in line. An
enemy with no attack it always uses also gets the generic NPC basic attack,
last in line: `abl.flurry.npc.melee` for a swordsman and
`abl.flurry.npc.ranged` for a rifleman. The priority is
`ablAbilityDataPriority` and the chance is `ablAbilityDataAIChanceToUse`, both
read from your install. `tor loadout <npc.…>` prints each ability's level,
priority, chance, range, cooldown, stun, slow and cost.

**Stuns and slows.** An ability that carries a stun holds its target still
and silent for the duration its effect names, and it breaks a cast the target
had started. A slow cuts the target's speed to the percentage its effect
names, for the same duration. A boss ignores a stun, though a slow still cuts
its speed. In the practice fights Hilt Strike stuns for 2 seconds, and
Electrocution and Force Grip stun for 3 seconds, because those are the
durations their effects carry. `tor loadout` prints a stun or a slow beside
the ability that has one.

**Each ability plays its own animation.** An ability's effect records name
the scripts (`epp.…`) it runs, and a script names the actions its caster
performs. The humanoid action table turns an action into a clip or into a
state in one of the game's animation networks. OpenHero walks that network
with the character's current inputs, such as its weapon and the side its
target stands on, to find the clip. The rules are in
[`MORPHEME-NETWORK-GRAPH.md`](MORPHEME-NETWORK-GRAPH.md). A body plays the first candidate its
own animation folder holds that fits the weapon it is holding, so a saber
clip never plays on a rifle. `tor plays <ability>` lists an ability's actions
and what each one asks for, and `tor clips --list <text>` searches the clip
names.

An ability whose clip comes in parts plays them in a row. For a channel,
the middle part repeats for as long as the channel lasts, and a channel
that breaks early skips straight to its end part. Saber Throw plays
its start, loop and end clips, and Blade Barrage its start, middle and end.

A basic attack lands its damage as several blows. Strike, Assault and both
Saber Strikes land three, and Hammer Shot and Rapid Shots land seven. Each
blow of a lightsaber attack plays the next swing in the game's order. The
Random Flurry Order option, on the Combat page of the Addons tab, plays them in
a random order instead. It is off by default.

Defensive cooldowns work. An ability whose effects raise defence or cut
damage taken puts a guard on its user for the effect's duration. The
reader takes the numbers from the effects' stat modifiers and damage absorb,
as swtor-dx12-emu reads them. Saber Ward gives 50% more defence and 25% less
Force and tech damage for 12 seconds. Reactive Shield cuts all damage taken
by 25% for 12 seconds, and Adrenaline Rush by 30% for 8 seconds. The defensives go on the bar after the attacks, and the one-button
rotation leaves them to the player. Passives (`ablIsPassive`) never go on
the bar. A heal used with an enemy or nothing targeted heals its caster, as
in SWTOR.

Force Leap carries its user to the target. Its effect record holds a
go-to-target action (action 20 or 51), and the sim moves the user along a
straight line to 1.5 metres short of the target over half a second, eased
in and out. The user cannot move by itself during the leap. The half
second is our choice. Ravage's Deflect plays one of the saber's 4 high
deflect clips at random.

**Ability sounds.** Abilities play the game's own sounds. Each ability's
effect scripts name Wwise sound events, either outright or through the
sound lists of the effect files they start. The program reads the sound
banks on a worker thread once the area is up (rather than stalling startup), and picks
one of each sound's variants at random every time. The sounds from a step
that runs on the hit, and those from the scripts the ability's effects run
on its target, play when the ability hits. The rest play when it is used.
`effects_volume` and `effects_reach` in `data/tuning/music.txt` set the
volume and how far away a sound fades to silence. `tor sounds <ability>`
lists an ability's sounds, and `--out <folder>` writes them as `.ogg` files.

Combat visual effects from `.fxspec` and `.prt` files now render in the viewer,
including billboards, depth-buffer soft particles, weapon trails, chained
lightning arcs, ground projectors, hit-flash lights, and projectiles. A sound
that an effect file starts on one of its own sub-effects, such as Cryo
Grenade's unfreeze, still plays at once instead of waiting for its sub-effect.

**Abilities come from the game data.** Each class names only its ability
packages, its disciplines' packages and its weapon. Everything else is read
from the install: which abilities the class has, their numbers and effects,
their animations and their English names (from the `str.abl` string table).
The basic attack is the first free striking ability with no cooldown and no
cast, preferring the game's `abl.flurry.` basics. The interrupt is the first
ability whose effects break a cast, that deals no damage and reaches a
target. These effect actions are played:

| Action | What it does in OpenHero |
|---|---|
| 2, stat modifier | defence and damage reduction while a guard lasts |
| 6, stun | the target cannot act or move |
| 12, heal | heals the target, or the caster without a friendly target |
| 16, movement speed | a slow below 100% |
| 20 and 51, to target | the user leaps to the target (Force Leap) |
| 22 and 70, restore | gives back Force or energy (Recharge Cells: 30) |
| 25, interrupt | breaks the target's cast |
| 30, absorb | cuts Force and tech damage while a guard lasts |
| 33, regenerate health | a rest: 7% of maximum health a second, out of combat only |
| 36, to caster | pulls the target to the user (Harpoon) |

A taunt holds an enemy on its user for 6 seconds, unless its own record gives
another length. Up to 3 self-only abilities go
on the bar, the rest first.

**Enemy spawner.** An area has the enemies that the game's data places there.
The spawner adds more. Open it with "Spawn an Enemy" in the Debug group of the
menu bar, or on the Testing page of the Preferences window. It lists every
enemy record in the install, which is every `npc.` record with an `enemy` part
in its name. Type any words of the enemy's name or of where it appears, in any
order, to narrow the list. The chosen enemy appears 4 to 12 metres from the
player, with its own abilities, look, weapon, clips and sounds. An enemy whose
record names no ability package fights with the game's generic NPC attack. The
spawner cannot place an enemy that is not a humanoid, such as a droid or a
creature, and the log says so. "Remove All Enemies", in the same two places,
takes every spawned enemy out.

**Restarting a flashpoint.** "Restart The Esseles", "Restart The Black Talon"
and "Restart Assault on Tython" (mostly outdoors), in the same two places, are
for testing. Each forgets everything about that flashpoint, also that it was
ever finished, takes its mission afresh (the solo one) and loads it from the
start, from wherever the player is. The Republic and the Empire fight different
bosses in Assault on Tython, and the player gets their faction's version; the
log says when only the other's was found. "Wipe Flashpoint Progress" forgets
all three and leaves the player in place, to test boarding for the first time.
Experience, credits, items, influence and light or dark side points already
given stay, but unclaimed rewards from the flashpoint go. Story missions that
lead to one (Forged Alliances) stay too. To start over a run without forgetting
the earlier ones, use Reset in the mission log.

**Practice foes.** `OPENHERO_PRACTICE_FOES=1` adds a set of practice foes to
an area. They stand in pairs, and both foes in a pair join the fight together.
The pairs stand about 15 metres apart where the floor has room, so the player
can take one pair at a time.

The practice foes fight as real enemy records: a Sith Warrior and a Jedi
Knight from the Foundry flashpoint up close, and a Foundry trooper at range.
Each uses its own record's abilities, and its health follows its rank. The
practice settings put a weak enemy at 40% of a standard enemy's health, a
strong one at 310%, an elite at 600%, and a champion or a boss at 4,000%.
Champions and bosses in solo story flashpoints have a quarter of that.
The ratios are settings in `data/combat/practice.txt`. An enemy fights at the
highest level its record names. A standard enemy has 75 health at level 1 and
450 at level 10. Above that it has a share of the player's base health at that
level, which falls from about 35% to 22% at level 50. These numbers come from
swtor-dx12-emu, and the ones above level 10 are an estimate. The player's health
comes from their level and their gear. The health numbers in `practice.txt` are
used only when the install's tables have none, and its level only where
no other level is known. `OPENHERO_FOES_AT_START=1` puts the practice foes
beside the player instead of in the middle of a warzone, for a quick test. It
works without `OPENHERO_PRACTICE_FOES` too.

**A test ground.** The Mandalorian Battle Ring (area 4611686308451564000) is
a good place to fight. Warzones and arenas have no arrival path, so the
player starts at the Republic team's respawn point and the practice foes wait
in the middle of the map.

The enemies fight back. Ranged ones cast a Force attack (purple): interrupt
it with Kick or get out of reach. In the action style, a melee character
can block a melee enemy's heavy wind-up (orange) to stagger that enemy. This
needs the Blocking rule, which is on by default there. Their damage comes from the
install's own tables. The practice settings set the health of each rank and a
scale on every enemy hit.

**Cover.** The cover key works in every combat style. A Sniper or a Gunslinger
rolls to the nearest cover spot within 15 m. The spots come from the area files
of the install. A spot gives 20% more defense against Ranged attacks from its
front. The character crouches in place when there is no spot in reach, and every
other class always does. An enemy has to see a character in cover at a height of
0.8 m, so a crate or a low wall hides anyone who crouches behind it. A standing
character is seen at 1.5 m. The roll's range and speed, the angle a spot
protects and the height of 0.8 m are inferred, because SWTOR's server decides them. The
[action camera design](ACTION-CAMERA-DESIGN.md#cover) has the details. Cover
spots have not been tested in the game yet.

**The action style's extra rules** are in the same document. None of them is
active in the Classic and Tactical styles.

## Targeting and movement

A left click in the classic camera picks whatever is under the cursor, nearest
first, but nothing behind a wall. The cursor may miss a body by 0.5 metres, or
by 2.5% of its distance when that is more. An enemy or another unit
becomes the target. An NPC or an interactable becomes the one Interact (F)
talks to while it is within reach, ahead of the nearest one. A second click on
the same NPC talks to them. A click on empty ground clears the target. A right
click on an enemy targets it and uses the basic attack, and a right click on an
NPC talks to them.

Movement blends the game's own forward, backward and idle clips. In the
classic camera the body turns toward the way it moves, as in SWTOR, so a
strafe runs sideways. In the action camera the chest stays facing forward
while the legs turn. A change of direction sweeps the body round at 700
degrees a second, so switching from a left strafe to a right strafe passes
through the front. `strafe_body_turn` and `body_turn_rate` in
`data/tuning/movement.txt` change this.

The keys steer the way SWTOR's do. The player runs by default. In the
classic camera, W and S move the character along the way it faces, not the
way the camera looks. A and D turn the character at 180 degrees a second,
and the camera turns with it. A standing turn plays the turn-in-place clip.
While the right mouse button is held, the character turns to face where the
camera looks, and A and D strafe instead. Q and E always strafe, except in
the action style, where Q blocks or aims. A gamepad stick still moves
relative to the camera, and the character turns to the way it goes.

Moving backward, straight or at a slant, goes at 60% of the run speed. The
humanoid character specification gives a back speed of 0.36 against a run
speed of 0.6, which is where the 60% comes from. Sprint makes the player 35%
faster out of combat, which is the Sprint ability's own multiplier, and the
run clip plays faster by the same share so the feet keep up. In the action
camera the character faces the camera, so a move toward the camera is a
backpedal at the same slower pace. The turn rate, the backpedal share, the
Sprint share and the clip speed-up are settings in
`data/tuning/movement.txt`, which the viewer reads again when it changes.
The turn rate is a guess until the game's own rate is found.

While the character runs forward or sideways without a mouse button held,
the classic camera swings back behind it. At the default rate of 2 a second
it closes about 86% of the gap in one second. A backpedal leaves the camera
where it is, so the player can watch what they back away from. Setting
`camera_follow_rate` to 0 turns the swing off.

The chest turns on top of the movement. It aims at the action camera's soft
target, or at the classic camera's tab target, and otherwise follows the
camera's yaw. While a ranged character aims in the action camera, the chest
follows the camera. The turn is shared down the spine and stops at 60 degrees, so
the legs can keep strafing while the shoulders face the target. The mannequin
and the placeholder player use the same idle and walk blend, and the area
NPCs share the skinned blend path.

A settings file saved before the Sprint row existed keeps its old bindings.
Open Options and bind Sprint once if Shift does nothing.
