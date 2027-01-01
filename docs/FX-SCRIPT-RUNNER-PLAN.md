# Live appearance script runner

This plan covers audit items S1 to S8 in `FX-PARITY-AUDIT.md`. It replaces OpenHero's fixed "use" and "hit" effect lists with the client's own way of playing an ability's effects: an appearance script that runs live for each cast. Item G1 (`FX-G1-PLAN.md`) is paused at step 2. Its remaining steps fit inside this work, as noted below.

## 1. What OpenHero did before this plan

This section describes OpenHero before the runner. Section 4 gives the current state.

- When a kit is built, the armory reads each ability's appearance scripts once. It sorts every effect they play into a fixed "use" list and a fixed "hit" list.
- Steps are filtered once, at load time. A step that needs a death blow, cover, stealth, a mount or being out of combat is always dropped. A step gated on a combat result is kept only if the result list includes a normal hit or a critical hit. So misses, parries, deflections and dodges never play their own effects.
- Scripts are kept or dropped by tests on their names, and some abilities have rules of their own. The audit lists all of them under stage 1.
- The fight's use event plays the "use" list, and each hit plays the "hit" list.
- A step runner (`openhero/src/epp_runtime.rs`) exists but is never created. Its condition numbers, result numbers, Else rule, guaranteed steps and appearance end were not checked against the client.

## 2. What the client does

These points come from the private notes and the game data. Section 3 records the checks.

- Every cast starts the appearance script. Steps without a trigger run at once.
- Other steps wait on one of eight trigger lists: caster animation notes (once, or every time), target animation notes, projectile collision, projectile proximity and projectile timeout (each by projectile name), guaranteed steps that run before the end if their trigger never came, and steps that run when the appearance ends.
- Each step's conditions are checked when the step runs, against the state of that cast.
- The script's commands play effects, projectiles, animations, sounds, camera shakes, barks and grunts. They also stop effects by handle, set variables, roll random values, fire hit notes, replay the appearance for the next combat result, and change dye.
- The runner itself is client HeroScript, not native code. `ReplayAppearance`, `GetNextResult` and `SkipNextResult` run only in HeroScript.

## 3. Research answers

Each question was answered from the client's compiled scripts and the game data. The raw findings are in the private notes. Every answer that is an inference is also listed in section 5.

### 3.1 Which scripts run for a cast

- An ability names its activation script itself. That script plays when the ability is used.
- Every other script is named by an effect of the ability. A sub-effect plays a script through a play-appearance action. The effect's appearance list repeats the same scripts, keyed by the sub-effect's position counted from 0, and marks the ones held while the effect lasts ("on apply").
- Variants of a script (by range, weapon, ammunition or talent) are not chosen on the client. Each variant sits in its own sub-effect, and the server checks each sub-effect's conditions. The client plays only the scripts of the sub-effects that ran. Section 3.7 describes how the effects run.
- A census of all 108,765 effect records found 39,144 sub-effects that play a script. Of these, 7,541 carry conditions of their own, 12,502 conditions in all. Most other gating sits on the action-less guard sub-effects described in section 3.7, so `IfCalledByEffect` is rare here. The conditions by kind, with the number of each, are: IsAlive 2,954; HasEffect 2,406; IsEnemy 1,362; IsPlayer 751; Else 680; InRange 639; IfDifficulty 605; HasAbility 324; IfElseBlock 263; IsObject 245; PassesConditional 245; NotHasEffect 243; RandomChance 212; IfPrimaryTarget 168; IsInCombat 152; IsFriend 141; IfCalledByEffect 132; IfToughness 129; IfNightmareMode 87; IfHealth 84; IsCompanion 82; IsNotPlayer 72; IsDualWielding 59; IfCharges 56; IsNotInCombat 53; IfWeaponType 50; IsClass 36; IfSpellHit 33; IsNotDualWielding 28; IsNotInCover 24; IsTargetCaster 24; IsWarzoneTeam 22; IfCasterPositioning 18; IsDiscipline 18; HasSpecifiedResourceAmount 15; IfFaction 12; IsNotStealthed 8; IfWeaponMode 8; IsEnemyNumber 7; HasEffectAtChargeCount 7; IsAlignment 7; IsCreatureType 7; IsPolymorphed 6; IsDead 5; IsStealthed 5; IsPartyMember 4; IsInCover 4; HasRangedWeapon 3; IsAlerted 3; IfResult 3; and IsArea 1. An earlier census in this document accepted both 0- and 1-based keys and counted 71,893 sub-effects; that count was too high.
- The same census counted the sub-effects that play a script by their trigger lists. 28,588 have no triggers and run when their effect is applied. The largest triggered groups are OnTick alone (2,180), OnPreRemove alone (2,070), OnApply with OnRefresh (1,146), OnTimerExpired (977), OnApply alone (703), OnApply with OnTick (572) and OnPreDamageTaken (456). The full list is in the census output.
- For example, Mortar Volley's long, middle and short range scripts sit in three sub-effects of one effect. Each is gated by an `InRange` condition with a maximum and a minimum distance in tens of metres: 10 and 2, then 2 and 1, then 1 and 0. The second and third also carry `Else`.

### 3.2 Conditions

All 43 condition numbers are named in the game's own enum. Every condition of a step is checked in order, and the first one that fails stops the step.

| Number | Condition | How it is checked |
| --- | --- | --- |
| 1 | Invalid | Passes. |
| 2, 3 | If alerted, if not alerted | The caster's alert state. |
| 4, 5 | If auto-attacking, if not | The caster's auto attack. |
| 6, 7 | If caster body type, if not | Integer list 63 holds body types (`effAppBodyType`: 2 humanoid and so on). |
| 8, 9 | If death blow, if not | The hit killed the target. |
| 10 | If not executed | Integer 58 is an appearance number. A negative number, or one past the count, passes. Otherwise the condition fails when that appearance has already executed. |
| 11, 12 | If has more enemies, if not | The caster has more enemies. |
| 13, 14 | If in combat, if not | The caster is in combat. |
| 15, 16 | If in cover, if not | The caster is in cover. |
| 17, 18 | If effect result, if not | Integer list 59 holds results. The current result matches a value when they are equal, or when one is a glancing critical hit (111) and the other is a critical hit (32) or a glancing hit (63). |
| 19, 20 | If stealthed, if not | The caster is stealthed. |
| 21, 22 | If target body type, if not | As 6 and 7, for the target. |
| 23, 24 | If target is caster, if not | The target is the caster. |
| 25, 26 | If weapon type, if not | Integer 4 is the actor, integer 60 the weapon slot (`cbtSlot`: 2 primary ranged, 3 secondary melee, 4 secondary ranged, 5 primary melee), bool 61 "drawn", and integer list 62 the weapon types (`cbtType`: 2 blaster, 3 lightsaber, 6 rifle, 7 double-bladed lightsaber, 8 cannon and so on). An empty slot fails. Type 1 in the list matches any weapon. |
| 27, 28 | If variable, if not | A script variable has one of the listed values. |
| 29 | Else | Fails when the last step checked passed. Otherwise it passes only when the last step's result was not a pass. |
| 30 | Random chance | Float 80 is a percentage. It passes when the percentage is at least a random draw from 0 to 100. |
| 31, 32 | Is alignment, is not | The caster's alignment. |
| 33, 34 | If target exists, if not | The script has a target. |
| 35 | Is class | The caster's class. |
| 36, 37 | If target is not the local ship, if it is | Space combat. |
| 38 to 41 | Caster and target body size | As the body types, for size. |
| 42, 43 | If mounted, if not | The caster is mounted. |

- After the checks, the client stores the step's result as a pass (1) or a fail (7). A pass sets "last step passed". A fail clears it, unless the failed step had an Else condition. This makes a run of Else steps an if and else-if chain.
- The combat results (`effResult`) that scripts test are 1 hit, 3 resisted, 10 immune, 30 miss, 31 parry, 32 critical hit, 53 deflect, 62 dodge, 63 glancing hit and 111 glancing critical hit. The unused runner OpenHero had used other numbers for miss, dodge, parry and deflect, and those were wrong.

### 3.3 Triggers

- One trigger list waits on caster animation notes. A step in it runs once per run, unless the script marks the step as repeatable. A census of all 20,655 scripts found 7,106 scripts that use it, with 70 different notes. The most used notes are 0 (2,311 scripts), 1 (2,265), 12 (1,691), 7 (1,111), 18 (860), 50 (733), 64 (728), 49 (419), 2 (393) and 51 (355).
- The repeatable steps are a map from a step number to yes. It is not a second list of notes, as this plan said before. A step in the map runs each time its caster note arrives. The weapon fire steps of bursts and channels use this, so one run fires every shot.
- The target note list is used by 119 scripts, with 11 notes: 1 (65 scripts), 12 (18), 47 (15), 50 (12), 0 (4), 48 (4), 2 (2), 99 (2), and 7, 10 and 11 (1 each).
- The projectile lists are keyed by projectile name. Their steps have no once-only check, so they run for every projectile of that name that comes near, collides or times out. The collide list is used by 1,266 scripts, the near list by 382 and the timeout list by 60.
- The guaranteed list is used by 4,336 scripts, and the end list by 395. The client runs the guaranteed steps that have not yet run in a separate pass, after which the end steps run.
- 229 scripts replay the appearance.

### 3.4 Combat results

- Each appearance keeps its combat results as a queue, and one of them is the current result. Before the script takes a result, the first one is current.
- `GetNextResult` takes the next result from the queue and makes it the current one. After the last result it answers 66 (terminate), and the current result stays. That answer stops only the pass over the steps without a trigger.
- `SkipNextResult` takes one result from the queue and leaves the current result as it is.
- `ReplayAppearance` runs the steps without a trigger again. An enemy's burst takes the next result and shoots again this way, until no result is left.
- A step reads the result that is current when it runs, and a projectile's collide step does the same. OpenHero also gives each launched projectile the result and the blow it was launched for. The held hits, the jolts and the blaster marks use those.

All the blows that one caster lands on one target with one ability in one step of the fight are one event. OpenHero starts one run of each hit script for a ranged event, and that run holds the results of all its blows in order. A hit script that launches the shots starts as soon as the fight has decided the blows. Any other hit script starts when the first bolt brings its blow, and each later bolt adds its result to the same run. Before, each blow started a run of its own.

### 3.5 Animation notes

- The note numbers are the event numbers of the animation files: 7 right weapon fire, 12 right weapon hit, 18 right swing start, 64 left swing start, 65 left weapon hit and so on. Note 0 is the start of a clip, 1 its end and 2 its blend-out.
- A `SetHitNote` command fires a note at once, without waiting for a clip.

### 3.6 End of the script

- The script ends when its appearance ends, by the rule G1 found. At that moment, the guaranteed steps that never ran, and then the end steps, run.

### 3.7 How an ability's effects run

- An ability lists its effects by id. Each effect is a list of sub-effects, and each sub-effect has triggers, conditions, a logic list and actions.
- A condition has a kind (`effCondition`), a negation flag (parameter 146), and the actor it checks (parameter 9: 2 the caster, 3 the target, 4 the primary target). Its other parameters depend on the kind. `InRange` has a maximum (66), a minimum (67) and a range check type (187, where 1 measures to the target's center). `RandomChance` has a percent chance (90). `IfWeaponType` has a slot (75) and a type (76). `HasEffect` has a set of effect tags; it looks for an effect carrying one of them.
- An effect has its own set of tags, which the has-effect conditions look for.
- The logic list combines a sub-effect's conditions in postfix order. Each entry either pushes one condition, by its key in the condition map, or applies an operator: 2 is AND and 3 is OR. For example, Force Lightning's tick sub-effect reads "10 Force, or (the Electric Induction talent and 9 Force)". A sub-effect with conditions and no logic list needs all of them.
- A call-effect action (`effAction` 5) runs another effect of the same ability, by its position in the ability's effect list (parameter 15). It may list the results the hit needs (parameter 141). Most calls from a hit list 63, 32 and 1: a glancing hit, a critical hit or a plain hit.
- Called effects begin with a sub-effect that has conditions and no actions, most often `IfCalledByEffect` and `IsAlive`, sometimes with `ImmuneByResolve` or `HasAbility`. These guard sub-effects decide whether the effect runs at all.
- Many abilities hold two copies of a debuff effect: one for a target that is not immune by resolve (a root) and one for a target that is (a slow). Both play the same debuff script.
- A talent's effects are often part of the base ability and are gated by `HasAbility`, which names the talent.
- Trigger numbers (`effTrigger`) include 2 OnTick, 3 OnTravelComplete, 4 OnDamageTaken, 5 OnPreRemove, 6 OnTimerExpired, 7 OnApply, 9 OnChannelingEnded, 10 OnDamageDealt, 12 OnPreDamageTaken, 13 OnDeath, 29 OnRemove, 30 OnRefresh, 31 OnPreDeath, 33 OnHealingTaken and 47 OnModalUserDeactivated (the second press of a toggled ability such as Phase Walk).
- The end script of a channel (`channel_end` in Force Lightning, `exit` in Full Auto, `end` in Mortar Volley) sits in a sub-effect of the channel's effect with the OnPreRemove trigger.

OpenHero's evaluator (`swtor_world::effect_program`) runs every effect of the ability when it fires. The ones meant to run only when called stop at their guard. Inside an effect it runs the sub-effects in order. A failed sub-effect with no actions stops the effect. A passed sub-effect plays its scripts and runs its calls. An `Else` condition passes only when no sub-effect since the last one without `Else` passed. A sub-effect with no triggers, or with OnApply, OnTick, OnRefresh or OnTravelComplete, plays at the hit. A sub-effect with OnPreRemove, OnRemove or OnChannelingEnded plays when the use ends. A sub-effect with only other triggers reacts to events OpenHero's fights do not raise, so it never plays. The inferred parts are listed in section 5.

## 4. Changes, in order

1. **Script data at load.** Done. The armory builds a plan for each script an ability can play. A plan holds the parsed script and each effect command's effect, resolved once with its roles, bones and projectile data and without any timing. The scripts the ability names itself start on its use and always play. The scripts its effects play carry a gate: the ability's effect program, the place of the play in it, and the results the hit needs. A gated script starts on the hit, or when the use ends for a script on a removal trigger.
2. **The runner.** Done. The runner is plain logic in the world crate (`appearance_script`), with tests. It runs untriggered steps at the start, note and projectile steps when they arrive, and the guaranteed and end steps at the end. It checks every condition by the client's rules, with the defaults in section 5 for state OpenHero does not have.
3. **Inputs.** Done. Each use of an ability starts its runs, and so does each hit. The blows of one ranged event share their runs (section 3.4). Before a gated script starts, the runner runs the ability's effect program on the fight's state and starts the script only if the program plays it at that place and the hit's result is one the call needs. A hit carries its combat result (hit, critical hit, parry, resist). The bodies report every animation note, including the built-in begin, end and blend-out notes. The projectile tracker reports collide, near and timeout events by projectile name. The end of each run's appearance ends the run. When the last run of a caster's use of an ability has ended, the ability's end scripts start.
4. **Outputs.** Done. `PlayFX` and `PlayProjectile` start their effect under the run's appearance. `StopFX` removes the effects started under its handle at once. Camera shakes, voice cues and weapon commands go to their existing players. `PlayAnim` on the caster goes to the caster's body (see step 8).
5. **Removal of the old path.** Done. The "use" and "hit" effect lists, their load-time step filter and trigger delays, the name rules that chose scripts, the `OPENHERO_OLD_FX` switch, the guessed channel and cast lifetimes of effects, and the unused `epp_runtime.rs` are gone. The body's clip list and the knockdown and stun scan now read the same script selection as the runner.
6. **Checks.** Partly done. Unit tests cover the evaluator's distance bands, its AND and OR logic, its negated guards, its call results and its removal triggers. Tests on the live game data cover Force Lightning (loop on use, end on removal), Mortar Volley (one distance band at 50, 15 and 5 metres), Force Leap (the leap plays, the no-charge variant does not, the root plays on a hit and not on a parry), Ravage (no slow without its talent) and Full Auto (damage on a hit and not on a miss, exit on removal). The traces of these five abilities through the running program are not done yet.

7. **Script sounds through the runner.** Done. A sound dummy is an effect whose name starts with `audio_`. It has no effect graph of its own. Its node binds the `@audio` parameter to a sound event, or to a start and stop pair written as "Play_x,Stop_x". It also binds `@audiostartdelay` and `@audiostopdelay` to its delays. Each dummy in a script now resolves at load to an effect that holds only that sound node, with the dummy's own volume, distances and start rule. The runner starts it like any other effect, under the run's appearance and its conditions. It goes to the effect sound player, which places it at its body, applies the delays, and plays the stop event when the effect ends. The old per-ability sound lists, the sound cues the fight pushed on each use and hit, and the step-condition sorter that guessed outcome sounds are removed. At load, the armory still reads ahead the sound files of every event the ability's scripts can play, so the first play does not wait for a decode. A read-ahead event plays every one of its layers, each as one of its variants picked at random. On Force Leap, Full Auto, Mortar Volley, Force Storm and Hammer Shot, all 34 sound dummies resolve to the same events as the old lists, in the same order. An earlier check found the same match on Force Lightning, Force Wave and Ravage.
8. **Animations from the runner.** Done. A census of the Sith Inquisitor, Trooper and Jedi Knight abilities found 814 caster animations in the scripts the plans hold. Of these, 453 are in scripts that start on use, 330 in scripts that start on the hit and 31 in scripts that start at the end. (The first count, 797, was taken while the script reader still chose the side from the wrong field; see the reader fix below.) Most instant abilities, such as Affliction, Force Pull and Guard, keep their main animation in a script that starts on the hit. OpenHero's fight lands an instant ability's hit in the same frame as its use, and only the target's reaction waits for the attacker's strike frame. So the hit's scripts already start in the frame of the use. The client also applies an instant ability's effects when it is activated. A cast's hit comes when the cast completes, and a channel's hits come with its ticks.
   - **Clip choices at load.** Each caster action of a plan carries its clip choices, in order of preference. These are the clip the action table gives the action, then the action's own name, then the clips of the network state the table sends it to. Each choice carries the table's flags for the action: whole body, locked in place, looping (the table's ambient flag), and its blend times. Actions on the target and overlay reactions carry no choices, because the target's reactions come from the fight's hit.
   - **Order in a frame.** The script runner now starts a frame's runs before the bodies take the frame's fight events. When a step plays a caster action, the runner sends its choices to the caster's body.
   - **The use.** When a body takes the use of an ability, it plays the first animation sent for that ability in that frame that fits its weapon and that its animation folder holds. The other animations of that ability sent in the same frame are dropped. This is the clip whose strike frame the target's reaction waits for.
   - **Later animations.** An animation sent in a later frame, such as a channel's loop after its start clip ends or a cast's end clip, replaces the clip the body is playing. A later animation of the same ability continues the same appearance hold instead of ending it.
   - **Loops and activations.** A clip the action table marks as looping loops only while the caster has a cast or channel running. Otherwise it plays one pass. When a caster's cast or channel ends, for any reason, the body stops its looping clip. The appearances of that use that wait on the caster's animation then end in the usual way. The ability's end scripts then play their end clips, such as Force Lightning's `fp_2h_elect_drain_end`.
   - **Removed.** The body's own clip table, which gathered every caster action of every script at load, and the chaining of a clip's later parts by name (`_start`, `_mid`, `_loop`, `_end`) are removed. The channel length table that repeated a middle part for the channel's time is also removed. A real ability whose scripts send no clip that fits the body plays no clip. OpenHero's own practice-arena abilities have no records or scripts, so they still take the body's clip for a combat role.
   - **Census of clip flags.** The action table marks 63 of the 814 caster animations as looping. 50 of these have "loop" in their name. The other 13 are in scripts that start on use, and they are cast and channel poses such as `AbilityCharge1HandUp`, `AbilityChargeBack` and `am_pace_inplace`. 5 clips with "loop" in their name are not marked as looping: Explosive Surge's and Neural Surge's `cb_bfg_armor_piercing_clip_loop` and Plasma Grenade's `cb_pistol_grenade_loop`. They play one pass. Every looping clip in a script that starts on the hit or at the end has an exit clip in a later step of the same script. These are the saber throw scripts, Censuring Slice and Fast Reload.

### Script reader fix: who plays an animation

A play-animation command names the caster's animation in `effAppParam_CasterAnim` (string key 11) and the target's animation in `effAppParam_TargetAnim` (string key 12). One command can name both. The names come from the game's `effAppParam` enum. The reader used to take key 12 as an "overlay" of the same actor, and it chose the actor from `effAppParam_IsCasterRanged` (int key 13), reading 0 as the target. So every melee attack, which has that flag at 0, was filed as a target animation and never played, and target reactions such as `OverlayDamage` were filed as caster animations. The reader now gives the caster key 11 with the caster's clip times (87, 88 and 103) and the target key 12 with the target's clip times (89, 90 and 104).

### Legacy paths removed after step 8

- The driver's "channel" flag on an action clip, which made a broken channel jump to its end part, is removed. Nothing set it.
- The census tool `script_selection_census`, which kept a copy of the removed name rules, is removed.
- The sound helpers that guessed when a script's sound plays from its step trigger, and that read a sound dummy's events for the caller to start, are removed. A cutscene's sound dummy and the character creator's sound dummy now resolve through the same sound node as an ability's sound dummy. The cutscene's dummy plays as an effect, so its distances, delays and stop event apply.
- Stopping a cutscene effect no longer plays a stop event made up from each start event's name. The effect's own sound node plays its stop event when the effect ends.

### Legacy paths that remain

- An action that names an attack state of the animation network instead of a clip (`Attack`, a numbered `Attack`, `KillBlow`, `RangeShoot` and the `RangeFire` states) plays the weapon's stock attack clip when no script clip fits. The NPC flurry scripts use these states. The networks' states cannot be read yet, so the state's real clip is unknown.

- The body still swaps a basic attack's clip for a random numbered variant of the same family (`cb_saber_attack_right_1` to `_6`), never the one it played last.
- The action table's network states are read only for the `SaberSpecial` actions; for other actions the action's own name stands in for a clip.
- Actions on the target and overlay reactions in scripts are not played. The target's hurt, defence, stun and knockdown animations still come from the fight's hit, as before.
- A sound event that loops, such as Full Auto's hum, plays its file once. Nothing stops it early, because the sound banks do not show which loop events have a stop event. The old ability sound path did the same.

### Conditions the evaluator does not check

These kinds always pass in OpenHero: IfDifficulty, IfNightmareMode, IfElseBlock, PassesConditional, IfPrimaryTarget, IfToughness, IfHealth, IfCharges, IsClass, IfSpellHit, IsWarzoneTeam, IfCasterPositioning, IsDiscipline, IfFaction, IfWeaponMode, IsEnemyNumber, HasEffectAtChargeCount, IsAlignment, IsCreatureType, IsPolymorphed, IsAlerted, IfResult and IsArea, and every kind the census did not meet. The kinds with fixed answers are listed in section 5.

## 5. Inferences

Each of these rules could not be read from the client. OpenHero uses them until better evidence turns up.

1. The guaranteed pass runs when the appearance ends. Its steps play no animations, because the animation they would follow is over.
2. A run whose results have not arrived yet counts as one ordinary hit for `GetNextResult`. One event can replay an appearance at most 16 times, which is OpenHero's own bound.
3. A later hit of the same use, such as a channel's next tick, adds its result to the use's run. A step that waits on a note and runs once per run may then run once more. A step that launches a projectile gets no such extra run, so a tick adds no bolt. Guaranteed and end steps are not replayed. A script without result commands moves on to the next result, and a script that takes its results itself keeps its place. This follows the client's "replay looping appearance" effect trigger. Hits in the same frame are the targets of one area attack and do not replay.
4. Until a hit arrives, a script sees an ordinary hit as its result. The client gets its results with the activation, and OpenHero's fight sends them with each hit.
5. A defended attack shows the way it was defended: a miss (30), a parry (31), a deflection (53) or a dodge (62). A shot that a lightsaber blocks shows as a deflection, a shot that another weapon blocks shows as a parry, and any other blocked attack shows as an ordinary hit.
6. `If not executed` with appearance number 0 fails when another run of the same script already played its first step for the same use, within 0.05 seconds. Another number is read as a step of the run.
7. The weapon check reads "drawn" as always true.
8. State OpenHero does not have gets a fixed default. Alerted means in combat. Auto-attacking and "has more enemies" are false. Every body is humanoid. Body size checks fail ("if") or pass ("if not"). Alignment and class checks fail. The target is never the local ship. Variables start unset.
9. A random variable roll is seeded by the run, so it is repeatable.
10. Effects that start after the appearance ended (from end steps) live by their own timeouts, and looping ones are not started.
11. An effect slot a script leaves to the default follows the body the script starts on: the caster for a use script and the target for a hit script.
12. The blend-out note (2) arrives together with the end note (1). A clip replaced before its end still reports both notes.
13. A caster note counts for a run only while the caster plays that run's ability animation. Notes from the 0.3 seconds before a run starts are given to it, because the body and the effects hear the same fight event in separate systems.
14. Every effect of an ability runs when it fires, and a called effect is held back only by its own `IfCalledByEffect` guard. The records do not say which effects run first.
15. A sub-effect whose conditions fail and that has no actions stops its effect. This matches every guard seen in the data.
16. An `Else` condition on a sub-effect passes only when no sub-effect since the last one without `Else` passed.
17. A sub-effect with no triggers in a called effect plays at the moment of the call. Its results requirement is the call's.
18. A has-effect condition passes only for an effect of the same ability applied earlier in the same run of the program. OpenHero does not track other buffs by tag.
19. `HasAbility` fails, because OpenHero's characters have no talents. `HasSpecifiedResourceAmount` passes. `ImmuneByResolve` fails. `IsCompanion`, `IsObject` and `IsPartyMember` fail. `IfToughness` passes.
20. On a hit, the target counts as alive, because the hit's effects check it before the hit's damage lands.
21. A cue without a target is a buff on the caster, so the caster is the target.
22. The distance for `InRange` is the straight-line distance from the caster to the target the hit names, in metres. The bounds are read in tens of metres, like every distance in the ability records.
23. A use is over, and its end scripts start, when the last of its runs has ended.
24. A script two sub-effects play starts once for a cue.
25. A clip the action table marks as looping loops only while the caster has a cast or channel running. Otherwise it plays one pass, because nothing in OpenHero's fight would end it. Whether the client reports an end note each time a looping clip wraps was not found.
26. When a caster's cast or channel ends, for any reason, the body stops its looping ability clip, and the appearances of that use begun before that frame that wait on the caster's animation end in the usual way. An appearance begun in that frame belongs to the activation's last hit and keeps its own hold.
27. In the frame of a use, the body plays the first of that ability's script animations that fits its weapon. The others of that frame are dropped. An animation in a later frame replaces the current clip.
28. A later animation of the same ability does not end that ability's appearances. Only another ability's animation ends them at once. A new use of the ability is different. Its scripts take over the caster's notes, so the scripts of the earlier use play no further note and launch nothing more (inferred). Projectiles in the air still land. Scripts of the same name take over after 0.05 seconds, and launching scripts of another name after 1 second, because the two hands of one use have a script each.
29. An effect with no live appearance and no authored master timeout, such as a voice or weapon carrier or an effect from a run's end steps, is removed after its start events have had one whole frame to run and no delayed start action still waits. Its sounds keep playing unless the sound has a stop event.
30. A buff hold lasts while the fight shows the ability's lasting effect on the holder. The fight shows it through its effect list (damage and healing over time, and debuffs), and through the guard, stun and slow states while the ability gives that state. If the fight never shows it within 0.5 seconds, nothing holds the appearance.
31. A command that plays on the caster's off-hand weapon names a point of that weapon. Both guns call the end of the barrel `fx_muzzle`, so the command's weapon role decides which gun fires. If the character has no off-hand weapon, the main one fires.
32. A cutscene's "Stop Character VFX" command stops the effect's master group, as the master's own stop trigger would. The client's handler for that command was not read.
