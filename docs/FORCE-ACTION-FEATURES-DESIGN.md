# Force action features design

This document plans five optional features for OpenHero.
Three are modelled on Star Wars: The Force Unleashed, and two are modelled on Jedi: Fallen Order and Jedi: Survivor.

| Feature | Model | What the player gets |
|---|---|---|
| Force throws on defeat | The Force Unleashed | An enemy defeated by a Force push or wave flies away and tumbles. |
| Returned blaster bolts | Fallen Order | A Perfect Block sends a blaster bolt back at the enemy who fired it. |
| Double jump | Fallen Order and Survivor | A second jump in the air, with a flip. |
| Force Grip on enemies | The Force Unleashed | The player lifts an enemy, moves them with the camera and throws them. |
| Force Grip on objects | The Force Unleashed | The player lifts a crate and throws it at an enemy. |

**Status.** This is a plan written on 30 December 2026. No code exists and nothing here has been tested.
The descriptions of the other games are from memory. Only their ideas are used. Every model, animation, sound and effect comes from the player's own SWTOR files.

The statements about OpenHero's present code were read from the code at commit `73e1c3e`.
Numbers marked "proposed" are starting values chosen by feel, and they need a playtest.

## Rules for all five features

- Every feature has its own switch, and every switch is off by default. With all of them off, the game plays exactly as it does now.
- The switches go on the Addons tab in Preferences, because SWTOR has none of these features.
- Returned bolts and Force Grip are action style rules, like Blocking. The Classic and Tactical styles never use them.
- Force throws on defeat and the double jump work in all three combat styles. Neither one needs the crosshair.
- The simulation decides every result, such as damage, who is hit and where a thrown enemy lands. It uses whole numbers and fixed steps, so that a later co-op mode can stay in step. The Rapier physics only draws the tumbling, and it never decides a result.
- Only the player uses these features. Enemies and companions do not.

| Switch | Setting name | Where |
|---|---|---|
| Force throws on defeat | `force_throw_deaths` | Combat page |
| Returned bolts | `action_return_bolts` | Action Style page |
| Double jump | `double_jump` | Combat page |
| Force Grip | `action_force_grip` | Action Style page |
| Force Grip on objects | `action_grip_objects` | Action Style page |

The checkbox for Returned bolts is grey while Blocking is off. The checkbox for Force Grip on objects is grey while Force Grip is off.
The preset "Action camera with all extras" should not turn these three on until each has been played.

## What exists today

| Part | Present state | Where |
|---|---|---|
| Ragdolls | They work, but only for a body that is about to be dismembered. Every other body plays its death animation. | `DefeatRagdolls::falls` in `crates/viewer_bodies/src/driven.rs`, filled by `dismember.rs` |
| Push at the moment of death | The driver accepts one, but only a test sets it. The game always uses the same two small default pushes. | `set_fatal_impulse` in `crates/swtor_physics/src/driver.rs` |
| Ground under a ragdoll | Each ragdoll lies on its own flat patch, 16 m wide. It meets no walls and no objects. | `spawn_for_defeat` |
| Knockback on living enemies | It works. The throw follows a ballistic arc from the ability's own momentum and pitch. A killing blow skips it. | `knock_back` in `crates/sim/src/aura.rs`, `ballistic_throw` in `crates/swtor_combat_data/src/auras.rs` |
| Perfect Block | It works. It lets 25% of the damage through and builds 1 Focus or Rage. | `block_strike` in `crates/sim/src/lib.rs` |
| Reflecting damage | It works for auras such as Saber Reflect. | `deflect` in `crates/sim/src/lib.rs` |
| Jump | One jump, from the ground only. | `Walk::jump` in `crates/viewer/src/state.rs` |
| Scenery | Crates are fixed scenery. Many are merged into larger meshes, and a merged object cannot be moved or hidden. | `crates/viewer_area/src/area_stream.rs` |

## 1. Force throws on defeat

### What the player sees

A Force Push that defeats an enemy throws the body away from the player. The body hits walls and floors, tumbles and comes to rest.
A stronger ability throws the body further.

### Rules

- The throw happens when the killing blow is a Force attack that has a knockback in SWTOR's data, such as Force Push, Force Wave and Overload.
- The direction and the speed come from the ability's own momentum and pitch. Force Push has a momentum of 3 and a pitch of 20 degrees. OpenHero turns that into 21.6 m/s, which is a throw of about 12 m.
- Any other Force attack that defeats an enemy gives a small shove of 4 m/s (proposed).
- Explosions, such as grenades, are left for later. The code first needs a reliable way to tell that an ability is an explosion.
- Weak and standard enemies fly the full distance. Strong and elite enemies fly half as far (proposed). Champions and bosses keep their death animation.
- Creatures and droids are thrown too, if a ragdoll can be built for their skeleton.
- Story characters whose death belongs to a scene are never thrown. The check that already protects them from dismemberment is reused (`may_cut`).
- Dismemberment wins when both would happen. The cut body then also gets the throw's speed.

### How it works

1. The simulation adds an event, `Thrown`, next to `Died`. It holds the direction, the speed and the time in the air. A killing blow skips knockbacks today, so the event has to be made where the blow lands.
2. The dead unit gets the same `Leap` that a living unit gets from a knockback. Its walking capsule already stops at walls. The simulation therefore knows where the body lies, and the loot is there too.
3. `DefeatRagdolls::falls` takes the body in, without a cut.
4. The ragdoll starts with the throw's velocity on the whole body. The present push is unsuitable, because it acts on the chest alone and is limited to 600 N·s.
5. The ragdoll world gets the real surroundings along the flight path. `Collision::visit_surfaces` supplies the walls and objects, and `terrain_y` supplies the ground, because `visit_surfaces` leaves the terrain out.

### Problems to solve

- **Gravity differs.** The ragdoll world falls at 9.81 m/s², and characters fall at 25 m/s². With the present value a body thrown by Force Push would fly about 30 m and not 12 m. A thrown ragdoll needs 25 m/s² during the flight.
- **Surroundings are never removed.** The ragdoll world can add level faces, but it can only remove ground patches. It needs a way to remove faces, or its memory use grows with every throw.
- **The drawn body and the loot can end up apart.** The tumbling body can roll away from the place the simulation chose. A click on the drawn body must still open the loot. A body that is more than 3 m away from its place (proposed) is slowed down in the air.
- **Cost.** At most 8 bodies are thrown at once (proposed). Any further bodies use their death animation.

## 2. Returned blaster bolts

### What the player sees

The player raises the lightsaber just before a bolt arrives. The bolt bounces off the blade and hits the enemy who fired it.

### Rules

- The player must hold a lightsaber, a double-bladed lightsaber or two lightsabers. Vibroswords and electrostaffs cannot return bolts.
- Only a Perfect Block returns a bolt. An ordinary block works as it does now.
- Only a Ranged weapon attack can be returned. Rockets, grenades, Force attacks and tech attacks cannot.
- Each bolt of a burst is judged by itself, as blocks already are. A burst inside the 0.25 second window can therefore return several bolts.
- The 1 second pause between two Perfect Block windows stays, so tapping the button does not help.
- The returned bolt always flies to the enemy who fired it. A version that follows the crosshair can come later.
- The bolt deals 100% of the damage the attack had before the block (proposed). The damage is scaled as the player's own, exactly as Saber Reflect does it.
- The bolt cannot miss and cannot be a critical hit. It can stop at a wall.
- A returned bolt cannot be returned again.
- If Saber Reflect is active, only Saber Reflect acts. The player never gets both.
- The Perfect Block keeps its present effects.

### The timing problem

This is the most important part of this feature.

The simulation decides a strike when the ability goes off, unless SWTOR's data gives the ability a travel time. The bolt that the player sees flies at about 40 m/s and arrives later. From 20 m away it needs half a second, which is twice as long as the Perfect Block window.
A player who blocks when the bolt arrives would therefore often be too late, although it looks right.

With this rule on, a ranged weapon attack at the player gets a travel time of its own if it has none. The speed is 40 m/s, the same as the drawn bolt. The simulation already has a list for strikes in flight (`flights`) and decides them on arrival, so the block is judged when the bolt reaches the player.
This changes when damage lands, so it happens only while the rule is on.

The first build step is a count of how many enemy blaster attacks have a travel time in SWTOR's data. That number shows how many attacks this affects.

### How it works

1. `block_strike` already reports a Perfect Block. Both places that call it, the first strike and the later shots of a burst, start the return.
2. The simulation adds a `Return` to a new list. It holds the shooter, the damage and the time of arrival. The list is part of `World::hash`, as `flights` is.
3. On arrival the shooter takes the damage. A shooter who died in the meantime takes none.
4. A new event, `BoltReturned`, tells the viewer to draw the bolt from the blade to the shooter in the colour it had before.
5. The player's body plays one of SWTOR's own lightsaber deflect animations, such as `cb_saber_deflect_high_right_1`, which lasts 0.93 seconds. There are matching ones for two lightsabers and for the double-bladed lightsaber.

SWTOR's script for the enemies' basic blaster attack already has an effect named `reflectBolt`, which starts when a parried bolt reaches the blade. It should be used for the returned bolt if it can be aimed at the shooter. Otherwise `BlasterBatchSystem::fire_bolt` can draw it.

## 3. Double jump

### What the player sees

The player presses Jump again in the air. The character rises a second time and turns one full flip in the direction they are moving.

### Rules

- The four Force classes can double jump. These are the Jedi Knight, the Jedi Consular, the Sith Warrior and the Sith Inquisitor.
- The character has one extra jump for each time in the air. Landing gives it back.
- It also works after walking off a ledge.
- The second jump replaces the upward or downward speed, so it feels the same on the way up and on the way down.
- The character can change direction. The second jump takes the direction of the movement keys at that moment.
- It costs nothing and has no cooldown. It breaks off casts as a normal jump does.
- It does not work while the character is stunned, rooted, knocked down, defeated, riding a vehicle, in a conversation or in cover.
- The Trooper, Bounty Hunter, Smuggler and Imperial Agent do not get it at first. SWTOR has jet pack jump animations for one and two pistols (`cb_pistol_jump_jet_start`), so a jet pack jump for the Bounty Hunter is a possible later step.

### Numbers

| Value | Single jump today | With the double jump (proposed) |
|---|---|---|
| Upward speed | 10.5 m/s | 10.5 m/s, then 9 m/s |
| Greatest height | 2.2 m | 3.8 m |
| Time in the air on level ground | 0.84 s | about 1.3 s |
| Speed at landing | 10.5 m/s | about 13.8 m/s |

The heights assume that the second jump is made at the highest point of the first.
A landing counts as hard from 15 m/s, so a double jump on level ground still ends in a normal landing.
The second speed goes into `data/tuning/movement.txt` as `air_jump_speed`, so it can be changed while the game runs.

### The flip

SWTOR has several flips, but none of them fits as it is.

| Animation | Length | Problem |
|---|---|---|
| `cb_2saber_backflip` | 1.07 s | It goes backward and is made for two lightsabers. |
| `em_back_flip_1` | 2.80 s | It is an emote, goes backward and is too long. |
| `em_cathar_flip_01` | 4.13 s | It is an emote and is too long. |
| `cd_force_flip_railing_01` | 6.93 s | It belongs to a cutscene and moves the character several metres. |

OpenHero therefore makes the flip from two parts.

1. **The pose.** The body blends into a tucked pose, which is one frame from the middle of a forward dive roll such as `cb_dive_roll_pistol_stand_forward_01`. The frame has to be chosen by eye. If no frame looks right, the pose is made by hand.
2. **The turn.** The whole drawn body turns once around its hips in 0.45 seconds (proposed). The turn starts fast and slows down at the end. The axis lies across the direction of movement, so the character flips forward, backward or sideways to match. A character who does not move flips forward.

The body then blends into the normal falling animation, which leads to the normal landing.
Only the drawn body turns. The walking capsule, the camera and the aim do not.
The backflip can be tried later for backward jumps with two lightsabers.

### How it works

1. `Walk` gets a count of air jumps and a function `air_jump`. The count goes back when `motion.grounded` is true.
2. `combat_input` calls it when a jump is pressed in the air and the rule allows it.
3. The animation driver gets a request for the flip. Its record of the fastest fall starts again at that moment, or a late second jump would end in a hard landing.
4. The body's transform gets the extra turn after the pose is made and before the cloth simulation runs.
5. The flip plays a Force jump sound from SWTOR's own files. The sound still has to be chosen.

### Problems to solve

- **Places the player should not reach.** SWTOR's areas were built for a jump of 2.2 m. A jump of 3.8 m can clear low walls and fences. OpenHero already puts a player back who falls out of an area. It does not stop a player who skips part of a mission. This is the main reason why the option is off by default.
- **Capes and robes.** One full turn in 0.45 seconds is very fast for the cloth simulation. The cloth may need to follow the body more closely during the flip.
- **Lightsaber trails.** The blade must not draw a swing trail during the flip.

## 4. Force Grip on enemies

### What the player sees

The player holds a key while looking at an enemy. The enemy rises into the air and hangs there. The enemy follows the crosshair while the key is held. The attack button throws the enemy where the crosshair points, and letting go of the key drops them.

### Rules

| Rule | Value (proposed) |
|---|---|
| Who can use it | The four Force classes |
| Who can be gripped | Weak and standard enemies |
| Reach | 20 m, with a clear line of sight |
| Longest hold | 4 s |
| Distance while held | 3 m to 15 m, changed with the mouse wheel |
| Fastest movement while held | 8 m/s |
| Cooldown | 12 s, from the end of the grip |
| Throw speed | 20 m/s |
| Damage from hitting a wall or the ground after a throw | 100% of a basic attack |
| Damage from hitting another enemy | 100% of a basic attack to each of them |
| Knockdown after a throw | 2 s |

- Strong, elite, champion and boss enemies cannot be gripped. A message tells the player why.
- An enemy in cover, an enemy with a full Resolve bar, an enemy immune to knockbacks and a friendly character cannot be gripped either.
- A gripped enemy counts as stunned. They cannot act, and their cast breaks. The grip fills their Resolve bar as a stun of the same length does.
- The player walks at half speed, cannot block and cannot use abilities. Jumping, rolling, being stunned or taking cover ends the grip.
- Damage to the gripped enemy does not end the grip, so a companion can attack them.
- A dropped enemy lands on their feet. A drop from more than 4 m knocks them down for 2 seconds and does no damage.
- An enemy cannot be carried through a wall, and does not leave the world. An enemy with nothing below them goes back to where the grip began.
- Enemies that missions protect from being killed stay protected. The throw's damage uses the same limits as any other attack.

### Controls

- The grip needs a key of its own, `Action::ForceGrip`. It is held.
- While it is held, the attack button throws and the mouse wheel changes the distance.
- The action style's gamepad layout has no free button. This is an open decision.

### How it works

1. The input layer adds four intents: start a grip, move it, throw and let go. The move holds a direction and a distance in whole numbers.
2. The simulation gives the held unit a `held` state and the player a `gripping` state. Both are part of `World::hash`.
3. In each step the held unit moves toward the wanted place, at 8 m/s at most. The line of sight check that shots already use stops it at walls.
4. A throw is a ballistic flight in the simulation, with a gravity of 25 m/s². Each step checks for a wall, for the ground and for the body of another enemy.
5. The viewer's step for enemies must skip a held or thrown enemy. It would otherwise pull them down to the floor through their walking capsule. On landing, the capsule starts again at the new place.
6. An enemy who lands far from home must not give up the fight in the air. The rule that sends enemies home waits until they stand again.

### Animations

SWTOR already has animations for both sides, and OpenHero already knows the enemy's set as `IncapKind::Lift`.

| Who | Start | Loop | End |
|---|---|---|---|
| Player, one hand | `fp_1h_tele_cast_right_start_1`, 1.07 s | `fp_1h_tele_cast_right_loop_1`, 1.07 s | `fp_1h_tele_cast_right_end_1`, 1.07 s |
| Player, Force Lift | `fp_force_lift_start`, 0.67 s | `fp_force_lift_loop`, 1.07 s | `fp_force_lift_end`, 0.93 s |
| Enemy | `dg_incap_lift_start`, 0.80 s | `dg_incap_lift_loop`, 1.33 s | `dg_incap_lift_end_1`, 0.73 s |

- The Force Lift set starts faster, so it is tried first.
- The enemy's loop raises the body by about 1.15 m by itself. The drawn height has to subtract that, or the enemy hangs too high.
- The throw uses the player's Force Push animation, `fp_force_push_1`.
- A thrown enemy plays `dg_incap_whirlwind_loop` in the air, and then the present knockdown and standing up animations.
- A creature or a droid without these animations keeps its idle pose and slowly tilts.

A living enemy does not become a ragdoll. The ragdoll code has no way to stand a body up again, and the animations above do not need one.
An enemy who dies from the throw becomes a ragdoll through feature 1, if that switch is on.

## 5. Force Grip on objects

### What the player sees

The same key lifts a crate when the crosshair is on one. The player throws it at an enemy, and it breaks the enemy's stance and does damage.

### Which objects

SWTOR's data does not say which scenery could move, so OpenHero needs its own list. The list is a text file, `data/tuning/grip_objects.txt`, with a model name and a weight class on each line.

The first list holds crates only. A count of placed models with "crate" in their file name gave these numbers.

| Area | Placed models | Most common ones |
|---|---|---|
| Tython | 198 | `all_item_rep_crate` (83), `all_item_con_crate_04` (65), `all_item_con_square_crate` (22) |
| Korriban | 745 | `kor_vodl_item_shipping_crate` (278), `item_con_plasteel_crate_02` (224), `item_con_plasteel_crate_03` (85) |

Every model has to be looked at before it goes on the list. The name alone does not show its size. Models whose names end in `_group` hold several crates in one piece and are left out.

These objects can never be gripped:

- objects that the player can use, such as chests, terminals and doors
- mission objects
- moving platforms and lifts
- an object with another object on top of it, because the upper one would stay in the air
- an object whose longest side is more than 2.5 m (proposed)

### Rules

- Reach, hold time, cooldown and controls are the same as for an enemy. An enemy under the crosshair is chosen before an object.
- A thrown object deals 150% of a basic attack to the first enemy it hits (proposed). Weak and standard enemies are knocked down for 2 seconds. Strong enemies are staggered for 1.5 seconds.
- Champions and bosses take the damage only.
- The object can be thrown when no enemy is near. It then does nothing but tumble.

### What happens to the object afterwards

The object tumbles, comes to rest, and fades away 10 seconds later. The original appears again in its place when the player is more than 60 m away, or when the area is loaded again (proposed).
A moved object has no collision after the throw. A crate that stayed solid could block a doorway and stop a mission.
Moved objects are not saved.

### How it works

1. **Drawing.** Objects on the list are kept out of the merged meshes and get an entity each. Destroyable objects are already handled this way. This costs draw calls, so the frame rate on Korriban has to be measured with the switch on and off. With the switch off, the area is built exactly as it is today.
2. **Collision.** `Collision::set_instance_active` turns the original's collision off when it is lifted, and on again when it comes back. It must not come back while a character stands inside it.
3. **Flight.** The simulation moves the object with the same code as a thrown enemy.
4. **Tumbling.** After the first impact, Rapier draws the tumbling with a simple box. It uses the surroundings from feature 1.
5. **Cover.** A cover spot within 1 m of a lifted object is switched off until the object comes back. Otherwise the player could take cover behind nothing.
6. **Marks.** Lightsaber cuts and blaster marks on the object are removed when it is lifted.

### Still unknown

- Whether the lamps' shadows are kept from frame to frame. If they are, a lifted crate leaves its old shadow on the floor.
- How many entities the unmerged crates add in the busiest area.

## Build order

Each step ends in something that can be played by itself.

| Step | Work | Size | Why here |
|---|---|---|---|
| 1 | Double jump | Small | It touches no combat rules. The look of the flip is the only real risk. |
| 2 | Returned bolts | Medium | Most of the rules exist. The travel time is the main work. |
| 3 | Force throws on defeat | Medium | It brings the real surroundings into the ragdoll world, which step 5 needs. |
| 4 | Force Grip on enemies | Large | It brings the hold and the throw into the simulation. |
| 5 | Force Grip on objects | Large | It needs steps 3 and 4. |

Following the project's rule for large projects, the code for all steps is written first, and the builds and tests come in one round at the end. Each step still gets its own commits.

## Tests

Automated tests in `sim`:

- With every switch off, a recorded fight gives the same `World::hash` in every step as before.
- A Perfect Block returns a bolt, and an ordinary block does not.
- A bolt that needs half a second is judged on arrival and not at the shot.
- A returned bolt can defeat its shooter, and does nothing to a shooter who is already dead.
- Saber Reflect and a Perfect Block together return the bolt only once.
- A grip is refused for each kind of enemy that cannot be gripped.
- A held enemy never passes through a wall.
- Two runs with the same intents give the same hash during a grip and a throw.

Automated tests in the viewer crates:

- One extra jump is allowed for each time in the air, and landing gives it back.
- A double jump on level ground does not end in a hard landing.
- The ragdoll world holds no more faces after 100 throws than after the first.
- A lifted crate has no collision, and has it again after it returns.

Traces on real game files, through the compiled game:

- Force Push, Force Wave and Overload as killing blows. The trace compares the landing place with the ability's own momentum and pitch.
- The enemies' basic blaster attack and one burst attack against a Perfect Block. The trace covers the shot, the block, the returned bolt, the sound and the damage.
- Force Grip on one human, one droid and one creature.
- Force Grip on one crate each on Tython and Korriban.

Checks by eye:

- the flip in all four directions, with a robe, a cape and each kind of lightsaber
- the height of a held enemy
- a body thrown against a wall, down a slope and off a ledge

## Open decisions

1. **Who can double jump.** This plan gives it to the four Force classes. The other choice is to give it to everybody.
2. **Where a returned bolt goes.** This plan sends it to the shooter. The other choice is the enemy under the crosshair.
3. **The key for Force Grip.** The keyboard needs a free key, and the gamepad needs a combination.
4. **Whether Force Grip is an extra key or an ability.** This plan makes it an extra key, like Bash. As an ability on the bar it would need an icon, a tooltip and a place in the ability list.
5. **Whether thrown crates disappear.** This plan removes them after 10 seconds, so that they cannot block the way.
