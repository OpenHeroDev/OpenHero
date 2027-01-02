# Action camera design

This document describes the action style, which is one of OpenHero's three combat styles.
The other two are the Classic style, which plays as SWTOR does, and the Tactical style.
The action style is off by default.

**Nobody has tried anything in this document in the game yet.** The code was finished on 29 December 2026.
It passes the automated tests, and cover was also run on the real files of one area ([Testing](#testing)).
Every number below was read from the code.
Numbers marked as inferred or as chosen by feel are not from SWTOR's data.

The action style replaces the plan in [`archive/ACTION-MODE-ESO-PLAN.md`](archive/ACTION-MODE-ESO-PLAN.md).

## Design rule

The player's aim picks the target, and SWTOR's own math decides the result.
The model is the action camera of Guild Wars 2.

- The crosshair chooses who an attack is for. The attack then uses the same range, accuracy, defense, critical and damage rules as an attack in the Classic style.
- Aiming never adds a second chance to miss. The Free aim switch is the only exception.
- Every rule that SWTOR does not have has its own switch.
- With every switch off, the action style is only a camera and a set of controls.
- The simulation reads the switches only while the action style is on. In the Classic and Tactical styles every one of these rules is off.

Three parts are not tied to the action style.

- **Cover spots** work in all three styles, because SWTOR has them.
- **The ability wheel** works in all three styles and has its own option.
- **The rules and the camera** are separate. The player can turn the action camera off with V and keep the action style and its rules. Aiming, the crosshair and the cover marker need the camera.

## Presets

The Action Style page on the Addons tab in Preferences has a preset list and one checkbox for each rule.

| Preset | Rules that are on |
|---|---|
| Action camera (default) | Blocking, Dodge rolls and Free aim |
| Action camera with all extras | Every rule except Headshots |
| Custom | Any other combination |

Choosing a preset sets all ten rules.
Changing a single rule shows Custom, unless the new combination matches one of the other two presets.
"Ground Abilities on the Target" is a control setting and does not belong to any preset.

## Rule switches

| Switch | Setting name | Numbers |
|---|---|---|
| Dodge rolls | `action_dodge` | A roll covers 4.5 m in 0.5 s. Direct attacks miss for the first 0.4 s. Its cooldown is 2 s. |
| Blocking | `action_block` | A block lets 50% of weapon damage through. A blocked hit costs the class's own resource. |
| Light and heavy attacks | `action_light_heavy` | A tap makes a light attack at 100% damage. A full heavy attack deals 160% damage. |
| Bash | `action_bash` | A bash reaches 3.5 m and interrupts a cast. Its cooldown is 3 s. |
| Break free | `action_break_free` | Breaking free gives 4 s of immunity to crowd control. Its cooldown is 15 s. |
| Off balance | `action_off_balance` | An enemy stays off balance for 5 s. A full heavy attack then deals 40% more damage. |
| Combat sprint | `action_sprint` | The character moves 35% faster for up to 8 s, and then has to rest for twice as long as it sprinted. |
| Free aim | `action_free_aim` | Attacks go along the crosshair's direction, up and down too. They need no target and can hit nothing. |
| Aiming bonus | `action_aim_bonus` | Aimed attacks get 5% accuracy and 10% critical chance. The character moves at 50% speed while aiming. |
| Headshots | `action_headshots` | A headshot adds 40% critical chance. |

### Dodge rolls

- The dodge key starts a roll. Pressing W, A, S or D twice within 0.25 seconds also rolls the character that way, as the camera sees it. The "Double-Tap Roll Dodge" setting turns this off, and it is on by default.
- With the dodge key, the character rolls the way they are moving. A character who stands still rolls backward.
- A roll costs nothing. The character can roll again 2 seconds after the last roll began. Blocking does not hold this back.
- A roll ends slows and stops new slows for 1 second.
- A roll breaks the character's own cast and ends blocking, aiming and sprinting.
- A rooted, stunned or knocked down character cannot roll.

### Blocking

- Only a character with a melee basic attack can block. The block button aims for everybody else.
- A block covers the front half circle, which is 90 degrees to each side.
- A block lets 50% of the damage of a weapon attack through.
- A block lets 65% of the damage of an instant single-target Force or tech attack through. It does nothing against Force and tech attacks with a cast time, against Force and tech area attacks, or against attacks on a patch of ground.
- A lightsaber that blocks a blaster shot turns the bolt aside. The character plays the deflection that SWTOR's own Jedi and Sith use, which has separate movements for one lightsaber, two lightsabers and a double-bladed lightsaber. The bolt flies to the blade and bounces off it. The bounced bolt hurts nobody, and the block costs the same and lets the same damage through as any other blocked shot.
- A blocked melee attack plays a movement over the raised guard. An ordinary block plays SWTOR's block, and a Perfect Block plays SWTOR's parry. SWTOR has one clip for both when the attacker stands to the side, so an ordinary block shows that clip at 60% of its strength there. A character without a weapon uses the parries for bare hands.
- The movement starts so that the weapons meet 0.3 seconds into it, when the attacker's swing lands. The parry that the attack's own script may ask for does not play as well.
- Blows that arrive close together share one movement, whether they are bolts or melee attacks. A later blow starts the next movement, which blends in over 0.1 seconds.
- The movement goes down with the guard when the player releases the button, bashes, is stunned or has the guard broken. It never delays any of these.
- A hit in the first 0.25 seconds of a block is a Perfect Block. It lets 25% through and costs nothing. It also builds 1 point for a class that uses Focus or Rage.
- The time for a Perfect Block opens at most once a second, so tapping the block button quickly is not better than one well-timed block.
- The character pays for at most one hit every 0.25 seconds, so a flurry does not empty the bar at once.
- The table below shows what a blocked hit costs.
- Focus and Rage start at 0 and are built by attacks. A character with too few points can therefore borrow up to 3 points for blocked hits. The next points the character gains pay those back first. The debt also ends when combat ends, when the character dies or is revived, and when Blocking is turned off.
- A block breaks when the character can neither pay nor borrow. The full damage then lands, and the block stays down until the player presses the button again.
- Blocking halves movement speed and stops the player from using abilities.
- Blocking an enemy's heavy blow staggers that enemy for 1.5 seconds. The enemy cannot be staggered again until 10 seconds after the stagger began. Bosses and champions cannot be staggered.

| Resource | Cost of a blocked hit |
|---|---|
| Force of a Shadow or Assassin | 10 of 100 |
| Force of a Sage or Sorcerer | 30 of 600 |
| Focus or Rage | 1 point |
| Energy or energy cells | 10 of 100 |
| Heat | adds 10 |

Only the first three rows matter today, because every class with energy, energy cells or heat has a ranged basic attack and cannot block.

### Light and heavy attacks

- Without this switch, holding the attack button repeats the basic attack.
- With it, a tap makes a light attack. Light attacks can be made once every 0.9 seconds and do not use the global cooldown.
- Holding the button charges a heavy attack. It is full after 1.2 seconds with a melee attack and after 1.4 seconds with a ranged one, and then goes off by itself.
- Letting go earlier makes a weaker attack that deals 110% to 145% damage.
- A full heavy attack restores class resources. It gives 18% of Force, energy or energy cells, or 3 Focus or Rage, or removes 18 heat.
- Without Free aim, these attacks go to the current target. The game refuses them when there is no target or the target cannot be reached.

### One melee swing per click

The preference "One Melee Swing per Click" is on at first. A settings file that has it off keeps it off. It changes the basic attack of a character who fights in melee range while the action camera is on.

- In SWTOR one use of the basic attack makes several swings, and every swing deals its damage at once when the attack begins.
- With the preference on, a click makes the first swing and deals only that swing's damage.
- Another click within 1.5 seconds makes the next swing. Up to two clicks are remembered while a swing is still going.
- A click that comes too early for the next attack is remembered for as long as an early ability press is, which the ability queue preference sets. The attack then starts as soon as its cooldown ends.
- Holding the button makes all the swings, one after another, at the speed of the normal flurry. The swings are 0.32 seconds apart for an attack of three swings. That spacing is the one the animation uses (inferred).
- Every swing of the attack is made. Some attacks land fewer hits than they have swings, and then the swings that are left over deal no damage. The same happens after a first swing that misses, is blocked, hits nobody or defeats its target.
- With "Light and heavy attacks" on, holding the first press still charges a heavy attack, and a heavy attack makes all its swings. Holding a later press makes the swings that are left.
- A later swing misses out on a target that has moved more than 2 metres beyond the attack's range. That distance was chosen by feel.
- The off-hand weapon strikes with the last swing.
- A block, a dodge, a cast, a stagger or a stun ends the attack, and so does any other attack.

- The option counts presses of the attack button only. The basic attack makes all its swings at once when the quickbar, the one-button rotation or Autoplay uses it.

### One shot per click

The preference "One Shot per Click" (`action_one_shot_per_press`) is off at first. It does for a ranged basic attack what "One Melee Swing per Click" does for a melee one. The two preferences are separate.

- In SWTOR one use of a ranged basic attack is a burst of several shots, and every shot deals its damage at once when the attack begins.
- With the preference on, a click fires the first shot and deals only that shot's damage. Another click within 1.5 seconds of the start of the attack fires the next shot. Up to two clicks are remembered while a shot is still going.
- Holding the button keeps firing at the speed of the normal burst. Two shots are 0.14 to 0.32 seconds apart. The time depends on the number of shots in the attack.
- Each shot goes where the crosshair points when it leaves, so the shots of one attack can hit different enemies. With Free aim a shot can also hit nobody. Without Free aim a shot waits until there is a target that it can hit.
- Each shot rolls by itself to hit and to crit. A shot that misses, or that defeats its target, does not take the later shots away.
- A burst that lands a random number of hits in SWTOR lands every shot here. The damage is the same on average.
- The animation shows only the part of the burst with the shot that was asked for. The bolt, the muzzle flash and the sound of a shot come from that part. The times before and after the shot were chosen by feel.
- The off-hand weapon strikes with the last shot. Its damage gets no bolt of its own when the animation has none for it.
- With "Light and heavy attacks" on, a heavy attack fires the whole burst.
- An attack with a cast time, a channel, a flight time of its own or an area is not split. No class's basic attack is one of these today.
- A block, a dodge, a cast, a stagger or a stun ends the attack, and so does any other attack.

### Directional melee swings

The preference "Directional Melee Swings" is off at first. It works with lightsabers, dual lightsabers and double-bladed lightsabers, and it does not need "One Melee Swing per Click". The movement keys then choose the animation of each swing of the basic attack. Damage, range and speed stay the same.

The keys work as in KJK, which takes them from Jedi Academy. They are read when a swing starts. The mouse has no part in it. A gamepad's stick works like the keys.

| Held keys | The blade travels |
| --- | --- |
| None, W or S | Straight down |
| D | From left to right |
| A | From right to left |
| W and D | From the upper left to the lower right |
| W and A | From the upper right to the lower left |
| S and D | From the lower left to the upper right |
| S and A | From the lower right to the upper left |

- SWTOR's data does not say which way a swing goes. The list of swings was measured from the path of the blade through the clips of the average male body (`crates/viewer_bodies/src/swing_ways.rs`).
- A heavy attack keeps its own swing.
- With "One Melee Swing per Click" on, the keys choose only the swings that are clicked. While the button is held, the rest of SWTOR's own flurry follows, and so do the next attacks.
- SWTOR has no basic swing of the double-bladed lightsaber that rises to the right. OpenHero plays the cut to the lower left backwards instead. The backwards swing starts just after that cut and ends in the ready stance.
- In SWTOR's own swings with two lightsabers to the right, to the upper right and to the upper left, the two blades go apart or go a short way. OpenHero plays their cuts to the left, to the lower left and to the lower right backwards instead.
- KJK's special attacks, such as its attack to the back, are not here.

### Swings that hit every enemy

The preference "Swings Hit Every Enemy" (`action_blade_sweep`) is off at first. A melee swing of the player then hurts every enemy that the weapon passes through.

- The viewer follows the drawn weapon through the bodies around it, as it does for the lightsaber cuts (`crates/viewer_fx/src/body_marks.rs`). When the weapon begins to touch a body, it tells the simulation, which decides whether that is a hit.
- A touched enemy takes what the target takes from the same swing. Every hit rolls to hit and to crit by itself. An attack of three swings can strike the same enemy three times, in the order of its swings.
- Two blades, or a blade that swings back, strike an enemy once. The least time between two strikes of one attack on the same enemy is three quarters of the time between two swings.
- The enemy has to be within the attack's range plus 2 metres, and in sight.
- The weapon deals only damage this way. The off-hand weapon's own damage, stuns and lasting effects still reach only the target.
- It works with attacks that have one target, including channelled ones. An area attack picks its own targets, and an attack with a cast time lands only after the cast.
- Without this preference, an attack made with Free aim hurts up to two more enemies in front for 50% of the damage. With it, those two take the full damage.
- A weapon without a light is followed along the longest side of its model (inferred). Bare fists touch nobody this way.
- It works with the Lightsaber Marks option off, and only within 25 metres of the camera.
- Blades that cross in the air do not stop each other.

### Bash

- The player bashes with the attack button while blocking. Bash therefore needs Blocking and a melee character, unless the player gives it a key of its own.
- A bash hits one enemy within 45 degrees of the front. It prefers an enemy whose cast can be interrupted.
- A bash can be used once every 3 seconds and locks the interrupted ability for 4 seconds.

### Break free

- Breaking free ends a stun, a knockdown or a stagger. It can be used once every 15 seconds.
- A block button and the attack button pressed together also break free, if Blocking is on and the character is melee.

### Off balance

- An enemy goes off balance when the player blocks its heavy blow or interrupts it with a bash.
- A full heavy attack on that enemy deals 40% more damage, knocks it down for 2 seconds and restores twice the usual class resources.
- The enemy cannot go off balance again for 15 seconds after it ends.
- The switch needs Light and heavy attacks, and it needs Blocking or Bash. The checkbox is grey without them.

### Combat sprint

- The character sprints while the key is held, for at most 8 seconds.
- After a sprint the character has to rest for twice as long as the sprint lasted. This is also so outside a fight.
- A sprint also ends when the character blocks, aims, rolls, takes cover, or is stunned.
- With the switch off, the same key turns SWTOR's own Sprint on and off.

### Free aim

- An attack goes to the current target if the attack can strike it. If there is no target, or it is dead, out of reach or behind a wall, the attack goes along the crosshair.
- Every ability that does damage can be used this way. Leaps, pulls and abilities that do no damage still need a target.
- An attack along the crosshair strikes an enemy in its path, or nothing. An attack that strikes nothing still costs its resource and starts its cooldown. It builds no Focus, Rage or other resource.
- A ranged attack follows the crosshair up and down. Its line starts at the character's eyes, and it strikes an enemy within 8 degrees or within 50 cm of that line.
- Every shot of a gun flies to the place under the crosshair, whoever the target is (see [Shots and the weapon](#shots-and-the-weapon)). If nothing is there, it disappears after 100 m at most.
- A melee attack ignores how far up or down the camera looks. It strikes enemies up to 2.5 m higher or lower.
- An area that needs a target, such as a grenade thrown at an enemy, hurts nobody when no enemy is in its path. This is also so when it lands on the floor beside an enemy.
- A melee attack aimed this way hits up to three enemies within 45 degrees of its direction. The second and third take 50% of the damage and must be within 4 m.

### Shots and the weapon

The rules and the picture are separate here. SWTOR's rules decide who is hit and how much damage the attack does. The crosshair decides where the shot is drawn. All of this belongs to the action style with its camera.

- Each shot goes to the place under the crosshair at the moment it leaves the gun. The shots of one burst can therefore go to different places.
- A shot at another body than the target lands on that body. The jolt, the blaster mark and the impact effect show there, on the part that the shot reaches. The target still takes the damage.
- The target's reaction and the damage number come when the shot has flown as far as the target stands, or when the shot ends, if that is earlier.
- A miss flies past the place under the crosshair.
- The crosshair passes over fallen bodies and hidden enemies. It also passes over fences that the camera passes through.
- A place beside or behind the muzzle cannot be shot at. The shot then ends 30 cm or more ahead of the muzzle.
- An attack that strikes several enemies sends one shot to the crosshair, which is the shot at the current target. The other shots fly to their own enemies.
- Beams, lightning, cones without a projectile, attacks at a place on the ground, and grenades thrown from the hand do not follow the crosshair.
- The character points a raised gun at the crosshair, up to 75 degrees up or down and up to 90 degrees to each side. The chest follows the crosshair even when another enemy is locked.

### Turning while a gun fires

This applies to every combat style.

- SWTOR twists the character's upper body toward the target while the legs face another way. The projectile starts at the muzzle and flies to the target. The game does not check which way the barrel points, and it does not turn the character. A rifle or a pistol seems to have no limit for this twist while it fires, which is inferred. A cannon stops at 45 degrees.
- OpenHero twists the player's chest up to 90 degrees and turns the drawn body by the rest. The turn of the body is OpenHero's own. It is only drawn, so the character's real facing stays the same.
- The gun stays on the target for 0.3 seconds after the last shot.
- Companions and enemies keep the older twist of at most 60 degrees.

## Waiting times and marks

Rolls, bashes, breaking free and sprints cost no resource. Each has its own waiting time, which the sections above give. OpenHero had a shared endurance bar for them before, and it is gone.

- The cooldowns are set back when the character is revived, and when their rule is switched off.
- A move that is not ready yet plays a low thud. Nothing shows on the screen.
- The numbers are OpenHero's own, because SWTOR has none of these moves.

Two marks belong to blocking. Up to three violet diamonds to the right of the crosshair show the Focus or Rage points that the player has borrowed. The words "Block broken" show above the crosshair for 0.9 seconds when a block breaks.

## Controls

The options screen can rebind every key and button below.

| Action | Keyboard and mouse | Gamepad |
|---|---|---|
| Attack (hold) | left mouse button | RT |
| Block, or aim with a ranged character (hold) | right mouse button or Q | LT |
| Bash | left mouse button while blocking | LT + RT |
| Abilities 1 to 3 | 1 to 3 | X, Y, B |
| Abilities 4 to 7 | 4 to 7 | RB + X, Y, B, A |
| Abilities 8 to 11 | 8, 9, 0, minus | LB + X, Y, B, A |
| Ability 12 | equals | RB + D-pad down |
| Abilities 7 to 12 with the left hand | E held with 1 to 6 | |
| One-button rotation | R | LB + D-pad up |
| Lock or unlock the target | middle mouse button | right stick click |
| Lock the next target | Tab | |
| Take or leave cover | C | D-pad up |
| Jump | Space | A |
| Dodge | left Shift | LT + A |
| Combat sprint (hold) | right Shift | left stick click |
| Break free | G | LT + RT while stunned |
| Interact | F | D-pad down |
| Other shoulder | H | D-pad right |
| Swap bars (Dual 5+1 layout) | ` | D-pad left |
| Action camera on or off | V | View |
| Free the cursor | B, or left Alt while held | |
| Ability wheel (hold, if the option is on) | T | LB + RB |

Dodge, bash, break free and combat sprint do nothing of their own while their switch is off.
LT + A jumps while Dodge rolls is off.
Bash has no key of its own.
A ranged character has no default control for Bash, and no default gamepad button for Break free, because both use the block button.

Ground abilities have two settings.

- **Ground-Target Quick Cast** is Off, Automatic or On. Off places the ability with a click. Automatic uses it when the key is let go. On uses it at the crosshair at once.
- **Ground Abilities on the Target** puts a harmful ground ability on the current target with no placement step. The player places it by hand when there is no target or the target is out of range. Healing abilities are always placed by hand.

A window, a menu, a conversation, a defeat or a loading screen ends the block, the aim, the sprint, the charge and the held attack.
The block or the aim starts again after a stun or a roll if the button is still held.

### Interact key

- The key uses what the crosshair is on, if the player can use it from there. If not, it uses the closest thing in reach. That is an NPC who talks or trades, a taxi droid, a corpse with loot, or an object such as a chest, terminal or door.
- An object that would turn the player away, such as one of another mission, is skipped. With nothing else in reach, the key says why the object cannot be used. A locked door is skipped without a message.
- A small yellow key hangs over the thing that the key would use. It is just above the nameplate, or where a nameplate would be. It shows the gamepad button after a gamepad was used. "Key Over What You Can Use" in Preferences turns it off.
- With nothing in reach, the key answers a holocomm call that is waiting. This works in every combat style, but not in combat, when SWTOR also dims the call button.
- Flags, ground markers and invisible aiming points are decorations. The key never uses them, unless a mission asks for it.
- "Interact Key Also Takes Cover" in Preferences lets this key take cover too. It is off by default and works in the action camera only. While the player looks at a cover spot, is in combat or is in cover, the key uses only what the crosshair is on. With nothing there it does what the cover key does. At any other time it works as described above, and it does not make the character crouch. The cover spot's marker names the Interact key when that key would take the spot.
- The classic camera has no key marker. It keeps SWTOR's order, in which the NPC the player clicked comes first.

### Mouse and windows

- The action camera lets go of the mouse while a window, a menu, a list or a dialog is open, and takes it back when the last one closes.
- OpenHero asks SWTOR's interface several times a second what it has open. Questions such as "Exit to Main Menu" and "Exit to Desktop" count too.

## Targeting and lock

The crosshair picks the target in two steps.

1. An enemy directly under the crosshair becomes the target. Each enemy counts as a capsule 0.8 m wide and 1.9 m tall.
2. If there is none, the visible enemy nearest to the crosshair becomes the target, if it is inside the weapon's cone.

The cone's size depends on the weapon ([Weapon feel](#weapon-feel)).
The camera finds enemies up to 40 m from the character. The camera's own distance behind the character does not shorten this.

- Another enemy has to be clearly nearer to the crosshair to take over.
- A target that slips out of the cone stays for 0.4 seconds.
- A target that the player clearly looks away from drops at once. The limit is twice the cone, with extra room for the body of a close enemy.

A lock keeps the target wherever the player looks.

- The lock button locks the enemy under the crosshair. It moves the lock if another enemy is locked. It ends the lock when the crosshair is on the locked enemy or on nobody.
- Tab picks the next enemy within 40 m and locks it. It takes enemies within 60 degrees of the view first.
- A lock ends when the enemy dies, goes out of sight or is more than about 40 m from the character.
- The locked enemy has an outline, and a rounded square appears around the crosshair.

SWTOR's option that picks the closest enemy by itself does nothing in the action camera.

## Aim mode

A character is ranged when their basic attack reaches past melee range.
The block button makes a ranged character aim.

- Aiming zooms in on the place under the crosshair, and that place stays under the crosshair. Most of the zoom is a narrower field of view. The camera moves only a little closer, and the zoom never brings it closer than 2 m to the character. While the player aims, the camera is at least 0.55 m to the side of the character. The zoom depends on the weapon.
- The character raises the weapon and follows the camera up and down.
- Aiming works with every switch off. It then changes no result and no speed.
- The Aiming bonus switch adds 5% accuracy and 10% critical chance to the damage of Ranged and Tech attacks made while aiming. It also halves movement speed. Force attacks, heals, damage over time and ground areas after their first hit get nothing.
- An attack keeps the aim it was made with. A cast, every tick of a channel and a shot in flight use the aim from their start.
- Aiming ends when the player lets go of the button. It also ends on a roll, a sprint, a stun, a stagger, a knockdown and a defeat.

## Headshots

This switch is off in both presets.

- The crosshair has to pass within 0.14 m of the head of the current target. The distance grows with the size of the body, and is 1.6 times as large on a gamepad.
- Nothing may stand between the camera and the head.
- The attack must be a single-target Ranged, Tech or Melee attack that can be a critical hit.
- A headshot adds 40% critical chance, up to 100% in total. This is a starting value and needs to be tuned in play.
- Only the player's own attacks can be headshots. Enemies and companions never make them.
- An enemy whose skeleton has no head cannot be hit this way.
- The crosshair turns orange over the head. Crossed bars show for 0.35 seconds when a headshot lands.

## Weapon feel

Each kind of weapon has its own crosshair, zoom and recoil.
All of these numbers were chosen by feel and need a playtest.
Recoil and crosshair spread are only for show and never change what an attack hits.

| Weapon | Cone (radians) | Crosshair size | Zoom (degrees) | Camera distance while aiming | Recoil (degrees) | Spread per shot | Spread lost per second |
|---|---|---|---|---|---|---|---|
| Melee | 0.22 | 1.0 | 0 | 100% | 0 | 0 | 1.0 |
| Pistol, one or two | 0.20 | 1.0 | 10 | 94% | 0.3 | 0.12 | 1.2 |
| Rifle | 0.18 | 1.0 | 15 | 91% | 0.25 | 0.10 | 1.0 |
| Sniper rifle | 0.07 | 0.55 | 27 | 86% | 1.4 | 0.60 | 0.8 |
| Assault cannon | 0.25 | 1.5 | 8 | 95% | 0.4 | 0.08 | 0.6 |
| Shotgun | 0.24 | 1.4 | 8 | 95% | 1.0 | 0.40 | 1.0 |
| Force or tech at range | 0.18 | 1.0 | 15 | 91% | 0 | 0.10 | 1.0 |

- The crosshair is the ring of SWTOR's own macrobinoculars view, read from the player's game files. OpenHero tints it by what it points at. A plain dot marks the middle.
- The crosshair shows only while the player is in combat. With the preference "Always Show Crosshair" (`action_crosshair_always`) it shows out of combat too. That preference is off at first. The crosshair always hides while the cursor is free and while the ability wheel is open. A stealthed character sees the stealth eye in its place, also out of combat.
- Plain bars and corners draw the crosshair if the game's pictures cannot be read.
- Aiming makes the crosshair up to 35% smaller.
- Shots can open the crosshair to at most 2.5 times its size.
- `magnetism_cone_rad` in `data/tuning/action.txt` widens or narrows every cone together. Its default is 0.18.
- Recoil moves only the drawn camera. The direction that attacks use does not move.
- The shotgun row is never used. OpenHero has no shotgun weapon type, and a Scoundrel's basic attack uses the pistol.

## Cover

Cover has two forms.

- **Crouching in place** works for every class, as it did before. Low cover also hides a character who crouches this way.
- **A cover spot** is a place that SWTOR's area files mark, such as the back of a crate. Only Snipers and Gunslingers can use one.

### Cover spots from SWTOR's data

Each room file of an area places cover points.
A cover point has a type, a position, a turn, the width of the edge and a point on the edge.
A survey of 17 areas found about 258,000 of them. The largest area has about 106,000.

| Type | What OpenHero does with it |
|---|---|
| Automatic | It becomes a cover spot. |
| Manual | It becomes a cover spot. |
| Exclusion | It is a box. Spots inside the box are left out. |

- One unit in the area files is 10 m. The simulation counts in centimetres.
- The protected front of a spot is the point's own negative z direction. Three checks on the data agree on this.
- The width is centred on the spot. The character goes to the nearest place along it.
- The height of the edge is kept for the height of the cover key's marker and for picking a spot with the crosshair. The simulation does not use it.
- Exact duplicates are dropped and the list is sorted, so each spot has the same number every time the area loads.
- The spots are loaded with the area and cleared when the player leaves it.
- A grid of 10 m squares keeps the search fast.

The `cover_points` example in `crates/cli` prints an area's points and the spots they become.

### Cover and line of sight

- Sight follows SWTOR's own rules. A standing character is seen at one point, 1.8 m above the ground.
- A character in cover is seen at two points. At a cover spot they are 1.4 m and 0.5 m above the ground. For a character who crouches in place they are 1.65 m and 0.8 m above the ground.
- One clear line to either point is enough to see the character. A crate or a low wall therefore hides a character only when it blocks both points.
- The character in cover looks out from the higher of the two points.
- An enemy who cannot see the character cannot attack them, and walks to a place with a clear line.
- The same rules decide whom the character in cover can attack, and whether an ally can see and heal them.
- This works in all three combat styles and for every unit in cover.

### Taking cover

- In the action camera, a gold marker on the ground shows the spot under the crosshair. The player's cover key hangs over the spot on a small yellow key, which looks like the Interact key's marker. Pressing it sends the character to that spot, also from another spot. The small key is hidden while the character is in cover, and when nothing is bound to taking cover.
- The Interact key's marker does not hang over a mission object within 3 m of the marked cover, or of the character in cover. Chests, terminals, doors, corpses and people keep it.
- Without a marked spot, the key leaves cover, or crouches in place.
- In the other styles, the key takes the nearest spot that can be reached, crouches when there is none, and leaves cover when the character is in it.
- The marker picks spots within about 12 degrees of the crosshair. A marked spot stays marked up to about 15 degrees. Another spot has to be about 3 degrees better to take over.
- Taking cover has a cooldown of 1 second, which is the cooldown of SWTOR's own cover ability. Leaving cover has none.
- Taking cover ends stealth. A roll of more than 50 cm breaks a cast that moving would break.
- Moving, jumping, rolling, leaping, being pulled and dying end cover.

### Protection

- Cover follows SWTOR's rule for its defense bonus. Snipers and Gunslingers with Hold Position have 20% more defense against Ranged attacks while they are in cover, from every side.
- Other player characters get no extra defense from cover. A cover spot adds none of its own.
- Enemies and companions in cover always have the 20%.
- Attacks marked in SWTOR's data as ignoring cover ignore all of this.
- A character in cover cannot be leapt to or pulled, and damage does not push their casts back.

### Inferred values

SWTOR's server decides these values, and the game files do not hold them.

| Value | OpenHero's number |
|---|---|
| Longest roll to a spot | 15 m |
| Roll speed | 20 m a second, and never shorter than 0.25 s or longer than 0.75 s |
| Height at which the way must be clear | 50 cm above the ground |
| Size of an exclusion box | 1 m from the middle to each side at a scale of 1 |
| An exclusion scaled by more than 100 | The whole area has no cover spots. One of the areas in the survey has such a box, with a scale near 1,000. |
| Direction of the edge | Across the spot's front |
| Points with a width of zero | They count as spots |
| Manual points | They count as spots |

The marker's angles are not from SWTOR either. They were chosen by feel.

### Cover animation, sound and dust

- A character with a pistol, two pistols or a rifle crouches in cover, rises to shoot and ducks again 0.6 seconds after the last shot.
- Going to a spot plays SWTOR's own dive roll for the held weapon, in one of four directions.
- A rifle uses the sniper's cover shots.
- Taking cover as a Sniper or Gunslinger plays SWTOR's own slide sound and dust.
- Characters with other weapons keep their usual pose.

## Ability wheel

The ability wheel is an option for every combat style. It is off by default and is modelled on KJK's power wheel.
It is on the Combat page of the Addons tab in Preferences.

- Holding the key opens a ring in the middle of the screen. The mouse or the right stick points at an entry. Letting go uses the lit entry, and letting go in the middle uses nothing.
- The ring holds the hotbar's abilities first, in the bar's order. An empty place on the bar leaves no gap. The kinds of item in the bag follow, then the toggles that are not on the bar, and then the character's other active abilities. The groups have a small gap between them. Passive abilities are left out.
- The items and toggles are the same ones that the Tactical style's cards hold. A toggle that is on shows ON.
- While the option is on, the quick keys use the wheel's places and not the bar's, also when the wheel is closed. Quick key 1 is the place at the top, and the numbers go around clockwise. The three kinds of item always count as places, also when the bag has none of a kind. The open wheel leaves such a kind out.
- A quick key whose place holds items uses the best item of that kind.
- The first two quickbars are hidden while the option is on and the wheel has a key on the device in use. The bars come back while the Abilities window or the Interface Editor is open.
- A click of the right stick in the open wheel opens its edit mode, and so does a click of the mouse wheel. The click does nothing else then. X picks up a place and swaps it with another one, A saves and B cancels. The places show the gamepad buttons of their quick keys, or Q1 to Q12. Only the edit mode shows them.
- Each loadout saves its own order. An ability that the character no longer has leaves its place to one that has none yet.
- The kinds of item are medpacs, stims and adrenals. Other usable items, such as grenades, are not on the wheel.
- Items of one kind share one entry. An outer rim lists each of them, best first. Pushing further out or turning the mouse wheel picks one.
- An entry does not show how many charges an ability has left.
- Items on the wheel do not work while SWTOR's Flash HUD is off. The hotbar itself cannot hold items.
- At most 28 entries and 7 rim items show at once. The mouse wheel turns a longer ring.
- The game runs at 25% speed while the wheel is open. The player can turn this off.
- An entry that cannot be used is dim, and the middle of the wheel says why or how long is left.
- The camera, attacks and target clicks wait while the wheel is open.
- A window, a menu, a conversation, a defeat or a stun closes the wheel, and it then uses nothing.
- In the Tactical style, the choice is lined up like any other.

## Saved settings and existing players

The switches are saved in `gameplay.txt` under the names in the table above. The value 1 means on and 0 means off.
The other new names are `action_ground_on_target`, `ability_wheel`, `ability_wheel_slow` and `action_interact_covers`.

- **A player who already used the action style** had all of its rules before the switches existed. When the saved style is Action and the file names none of the ten rules, OpenHero turns on "Action camera with all extras".
- **Every other player** gets the "Action camera" preset. Switching style saves the play settings before the style, so a player who tries the action style for the first time is not mistaken for an older one.
- **A player with the older "Action camera" preset** had only Blocking on. They get the present preset and the dodge on a double tap once. The line `action_defaults 2` in the file marks that this was done, so a player who turns one of these off later keeps that choice. Any other combination of rules stays as it was.

Saved controls of the action style are updated once. The line `action_controls 1` in the file marks that this was done.
Only keys and buttons that still have their old default change.

- The middle mouse button changes from Bash to the target lock, if no other key locks the target.
- E becomes the key for abilities 7 to 12, if it is free.
- LB and RB become modifiers if both still have their old slots or none. Abilities 4 and 5, which they used to hold, are then on RB + X and RB + Y.
- D-pad up changes from the one-button rotation to cover.

Turning the ability wheel on gives it T, and LB + RB on a gamepad that uses both as modifiers. A key that is in use is not taken. A player who removes the wheel's key does not get it back.

An older OpenHero build cannot read the updated control files of the action style and uses its default controls instead.

## Code layout

| Part | Where |
|---|---|
| Rules, cooldowns and costs | `crates/sim/src/action.rs` |
| Cover in the simulation | `crates/sim/src/lib.rs` |
| Cover spots from the area files | `crates/swtor_world/src/cover.rs` |
| Settings and presets | `crates/input/src/options.rs` |
| Controls and their update | `crates/input/src/lib.rs` |
| Targeting, cover marking, weapon feel, aim zoom and wheel logic | `targeting.rs`, `cover.rs`, `weapon_feel.rs`, `camera.rs` and `wheel.rs` in `crates/play/src` |
| Switches turned into rules | `action_rules` in `crates/openhero_state/src/lib.rs` |
| Input, aiming, headshot test and recoil | `crates/viewer_combat/src/combat_input.rs` |
| Crosshair, Interact key marker, block marks and cover marker | `crates/openhero/src/action_hud.rs` |
| Wheel drawing and use | `crates/openhero/src/flash/ability_wheel.rs` |
| Cover poses | `crates/viewer_bodies/src/cover_anim.rs` |
| Cover sound and dust | `crates/viewer_fx/src/fx/cover_fx.rs` |

A change to the rules has to go through `World::set_rules`, which also clears what a switched-off rule left on each character.

The files in `data/profiles` list the default controls. The `write_profiles` example of the `input` crate writes them again after a change.

## What changed in the other styles

- The Classic and Tactical styles no longer have the free 4 m dodge.
- The second shot of a flurry and the shot of an off-hand weapon now meet the defense that cover gives.
- A kill by the off-hand weapon after the main hand missed is now reported.
- Low cover hides a character who crouches in cover.

## Testing

These results are from 29 December 2026.

- The automated tests of the crates that this work changed pass.
- The existing traces on real game data pass. They cover blasters, lightsabers, lightning, particles, dodge rolls and other effects.
- The crosshair's pictures are read from the install at the expected size.
- Every cover clip exists in the two humanoid clip folders that the test reads. SWTOR's cover script brings its dust and its slide sound.

The test `crates/viewer_area/tests/cover_live.rs` sends a character to a sample of Tython's cover spots, with the area's real walls and terrain.

| Step | Spots |
|---|---|
| Tried, starting 3 m behind the spot | 204 |
| Reached | 173 |
| Reached, and a standing character is visible to an enemy 10 m in front | 108 |
| Of those 108, a crouched character is hidden | 58 |
| Of those 108, the character can shoot back | 107 |

About half of the exposed spots therefore give the extra defense without hiding the character.
At one spot the enemy could see the standing character, but the character could not see the enemy. The area's collision can answer differently for the two directions of one line. Cover did not cause this, because the character's own view is the same with and without it.

**Look at these first in the game:** the roll to cover, the cover poses, the head test on real skeletons, and the strength of the recoil.

## Not done

- **Assault cannon.** It has no aiming pose.
- **Hits in cover.** A character in cover plays the standing hit reactions.
- **Headshot mark.** The mark can appear before the damage number while a shot is in flight.
- **Gamepad.** The Classic and Tactical styles have no button for the ability wheel.
- **Companion orders.** The action camera has no way to order a companion to attack or move.
- **Weak points on droids and beasts.** Only a head joint counts. An enemy without one has no weak point.
- **Shotgun feel.** The numbers exist, but nothing chooses them.
- **Standing beside a corner.** SWTOR has poses for cover on the left and right side. OpenHero uses only the crouch, except for a body type that has no crouch.
