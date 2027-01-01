# Hydra Scripting Parity Specification

This document specifies the observable data model, event lifecycle, condition evaluator, actor resolution rules, and command semantics for Hydra scripts (`hyd.*` records) in OpenHero. It covers every known field, trigger setting, event, actor selector, condition, presentation command, and state command. Every behavior that could not be confirmed from game data or observed runtime behavior is marked as an explicit inference.

## 1. Script Data Model

A Hydra script is a game-object record whose name begins with `hyd.`. Each script holds a map of named events (`hydScriptMap`) and a toolbox of typed variables (`hydToolbox`).

### 1.1 Toolbox Variables

Each toolbox entry is keyed by a 64-bit integer and carries these fields.

| Field | Type | Meaning |
| --- | --- | --- |
| `hydFQN` | string | The variable's name, such as an NPC record, a mission hook, or a conversation. |
| `hydHintID` | ref | The referenced room instance, record id, or mission variable key. |
| `hydObjectType` | enum | The variable's actor category, numbered 1 through 40. |
| `hydTag` | string | A prototype or designer tag used when searching for matching world objects. |
| `hydObjectSearchScope` | enum | How the runtime resolves a tagged variable (1 through 4). |
| `hydCompiledIdList` | list | Compiled id list attached to the variable. |

The `hydObjectSearchScope` enum defines four lookup modes.

1. `SEARCH_SCOPE_INSTANCE` resolves the specific placed instance named by `hydHintID`.
2. `SEARCH_SCOPE_TAG_NEAREST` searches the current area for the placement matching `hydTag` that lies nearest to the script's host object.
3. `SEARCH_SCOPE_TAG_ALL` matches every placement in the current area that carries `hydTag`.
4. `SEARCH_SCOPE_TAG_REFERENCE` resolves by tag reference.

The `hydObjectType` enum defines 40 actor categories, numbered from 1 to 40: `UNKNOWN` (1), `PLACEABLE` (2), `NPC` (3), `STAGE` (4), `PLAYER` (5), `VARIABLE` (6), `SPAWNER` (7), `ITEM` (8), `ABILITY` (9), `MAPNOTE` (10), `WORLDBUILD` (11), `HOOK` (12), `AMBIENT` (13), `OBJECT_SELF` (14), `INSTIGATOR` (15), `SPEAKER` (16), `LISTENER` (17), `COMPANION` (18), `TRANSMISSION` (19), `CONVERSATION` (20), `VARIABLE_STRING` (21), `GROUP` (22), `QUEST` (23), `TRIGGER` (24), `ENCOUNTER` (25), `PHASE_OWNER` (26), `PHASE_OCCUPANTS` (27), `NEAREST_PHASE_OCCUPANT` (28), `DYN_PLACEABLE` (29), `GYP` (30), `WZ_ARBITER` (31), `WZ_COUNTER` (32), `WZ_CONTROL_STATE` (33), `WZ_SCORE` (34), `WZ_TEAM` (35), `VARIABLE_ITEM` (36), `WZ_TIMER` (37), `REGION` (38), `REGION_OCCUPANTS` (39), and `DYN_PLACEABLE_ACTUAL` (40).

### 1.2 Trigger Block Settings

Each event carries a `hydTriggerBlock` settings object that controls who may trigger the event and how the trigger deactivates or re-arms. Boolean flags are omitted from the serialized object when false.

| Member Field | Type | Meaning |
| --- | --- | --- |
| `hydTriggerInstigatedByPlayer` | bool | True when a player character may fire the event. |
| `hydTriggerInstigatedByCompanion` | bool | True when a companion character may fire the event. |
| `hydTriggerInstigatedByNpc` | bool | True when a non-player character may fire the event. |
| `hydTriggerInstigatedByCustom` | bool | True when the event restricts instigators to the custom list. |
| `hydTriggerCustomInstigators` | list | Actor keys allowed to fire the event when custom instigators are enabled. |
| `hydTriggerDeactivateForInstigatorOnly` | bool | Legacy flag restricting deactivation to the instigator alone. |
| `hydTriggerReactivateAfterTimer` | bool | True when the trigger re-arms automatically after a cooldown period. |
| `hydTriggerReactivateTime` | float | The cooldown duration in seconds, ranging from 0.01 to 6000.0 seconds. |
| `hydTriggerDeactivateFor` | enum | Controls who the trigger deactivates for after firing. |

The `hydTriggerDeactivateFor` enum has four values, numbered from 1 to 4.

1. `hydTriggerDeactivateUninitialized` means no deactivation scope was authored.
2. `hydTriggerDeactivateInstigator` deactivates the trigger only for the actor that fired it.
3. `hydTriggerDeactivateGroup` deactivates the trigger for the instigator's group.
4. `hydTriggerDeactivateEveryone` deactivates the trigger for all actors in the area.

When `hydTriggerReactivateAfterTimer` is true and `hydTriggerReactivateTime` is positive, the runtime records a reactivation deadline equal to the current area time plus `hydTriggerReactivateTime` seconds. Subsequent firings for the same trigger and event are ignored until the deadline passes.

A trigger with a deactivation scope and no `hydTriggerReactivateAfterTimer` runs each group of its actions only once in an area visit. Doors name a timer, and one-time events such as the boarding pods of the Esseles do not. **Explicit inference:** a firing whose conditions fail does not use the trigger up, and another group of the same event can still run.

For volume crossings (`On Enter` and `On Exit`), a player crossing fires the event if `hydTriggerInstigatedByPlayer` is true, or if neither `hydTriggerInstigatedByCompanion` nor `hydTriggerInstigatedByNpc` is true. A companion crossing fires the event only when `hydTriggerInstigatedByCompanion` is true and `hydTriggerCustomInstigators` is empty or matches the companion. An NPC crossing fires the event only when `hydTriggerInstigatedByNpc` is true.

### 1.3 Groups, Action Blocks, and Extra Fields

An event holds an ordered list of groups (`hydScriptBlocks`). Each group holds a condition block (`hydConditionBlock`) and an ordered list of action blocks (`hydActionBlocks`). Inside `hydConditionBlock` live `hydConditions`, `hydConditionOperator`, `hydConditionSubBlocks` (depth 0 in all 99,088 live blocks), `hydCompiledConditionList`, and the optional random-draw weight `hydConditionWeight` (present on 11,810 live condition blocks). Each action block holds a delay offset in seconds (`hydActionTime`, non-zero on 21,079 of 120,151 live blocks) and an ordered list of commands (`hydActions`). Each command holds a name (`hydAction`), a value string (`hydValue`), an actor key (`hydObject`), an optional ignore flag (`hydIgnore`, appearing on both 7,777 actions and 925 condition terms), an optional modifier string (`hydOptions`), an optional `hydWait` flag (1,987 live actions), an optional `hydQueueObject` actor key, and six typed option maps (`hydOptionIntValues`, `hydOptionStringValues`, `hydOptionIdValues`, `hydOptionFloatValues`, `hydOptionBoolValues`, `hydOptionStringToStringMaps`).

Scripts and events can also carry `hydFireAllPassingBlocks` (bool, true on 412 live events), `hydIsSpace` (bool, true on 342 live scripts), and `hydScriptFQN` (ref). When `hydFireAllPassingBlocks` is true on an event, the runtime evaluates every group and runs all groups whose conditions hold instead of stopping after the first matching group. Live comparison operators in `hydAction` may be HTML-escaped (`&lt;`, `&gt;`, `&lt;=`, `&gt;=`) and must be unescaped before evaluation.

## 2. Execution, Timing, and Recursion Rules

### 2.1 Group Selection and Weighted Random Draw

When an event fires, the runtime evaluates each group's condition in authored order.

1. If a group's condition evaluates to `unknown`, the selection goes on to the next group. The first unknown group runs only if no later group holds.
2. If `hydFireAllPassingBlocks` is true, every group whose condition evaluates to `true` runs in authored order.
3. Otherwise, the runtime finds the first group whose condition evaluates to `true`.
4. If that first true group has no `hydConditionWeight`, it runs alone.
5. If that first true group carries a positive `hydConditionWeight`, every subsequent group in the event that also evaluates to `true` and carries a positive weight joins a weighted candidate pool.
6. The runtime picks one candidate from the pool with probability equal to that candidate's weight divided by the sum of all candidate weights.

### 2.2 Three-Valued Condition Evaluation

Conditions evaluate to `true`, `false`, or `unknown`. When a compiled postfix condition list (`hydCompiledConditionList`) is present, it is authoritative; a malformed postfix program evaluates to `unknown` rather than falling back to the flat list. When no compiled list is present, the runtime drops every term marked `hydIgnore == true`, applies each term's own `not` modifier (`hydOptions == "not"`), and folds the remaining terms using `hydConditionOperator` (`and`, `or`, or `not`).

- In `and`, any `false` term produces `false` even if another term is `unknown`; otherwise any `unknown` term produces `unknown`; otherwise the result is `true`.
- In `or`, any `true` term produces `true` even if another term is `unknown`; otherwise any `unknown` term produces `unknown`; otherwise the result is `false`.
- In `not`, `true` becomes `false`, `false` becomes `true`, and `unknown` stays `unknown`.
- An empty flat condition list with no compiled program evaluates to `true`.

### 2.3 Action Block Offsets, Waits, and Callback Timers

Each action block executes its commands in order while skipping any command marked `hydIgnore == true`.

- `Wait <seconds>` holds back every subsequent command in the same action block (including timers and state transitions) by the specified non-negative number of seconds.
- `Transition to State` takes effect at the enclosing block's `hydActionTime` offset plus any preceding `Wait` delays.
- When several placed objects share the target's record, the toolbox entry's reference holds the room instance id of the one that is meant. Only that object changes its state. An entry whose id is not placed in the area means every object of the record.
- `Set Callback Timer <seconds>` schedules an `On Timer Callback` event on the command's target actor at `now + block_delay + seconds`. The scheduled callback sets `instigator = owner.self` and clears `targets`. One actor may have multiple callback timers pending at the same time; due timers fire in ascending deadline order.
- `Clear All Callback Timers` cancels every pending `On Timer Callback` scheduled for the target actor, including timers still waiting on a block delay, while leaving `Wait`-delayed commands from already running groups intact.
- `Clear Actions` cancels both pending callback timers and `Wait`-delayed commands for the target actor, and clears that actor's current `Set Target` binding.
- When the player switches areas or an actor despawns from view, all pending timers and delayed actions owned by that actor are cleared.

### 2.4 Linked Script Recursion Limits

`Execute Hydra Script <script>[:<custom>]` invokes `On Custom` (when no suffix is given) or `On Custom:<custom>` on the named script. The command's resolved target actor becomes `self` in the linked call, while the original `instigator`, `phase_owner`, and `targets` propagate forward.

To prevent infinite loops, the runtime enforces two cascade limits across a single synchronous event dispatch chain.

- Maximum nesting depth is `64`.
- Maximum total linked events fired in one cascade is `1024`.

If either limit is exceeded, the runtime refuses the call, logs the limit once per script and event, and returns without crashing.

## 3. Actor Selectors

Every command and condition names an actor key (`hydObject`), and some commands (`Set Target`, `Set Facing`, `Set Active and Owned`) also name an actor selector in their value string. Built-in selectors use the 64-bit FNV-1a hash of the upper-cased selector name.

| Selector | Resolution Rule |
| --- | --- |
| `SELF` / `OBJECT SELF` | The entity or object running the script. An actor key of `0` or an unnamed, untyped toolbox entry also resolves to `SELF`. |
| `INSTIGATOR` | The character or actor that caused the event (for example, the player crossing a volume, using a placeable, or killing an NPC). |
| `INSTIGATOR GROUP` | The instigator's party. In single-player OpenHero, this resolves to the local player when the instigator is the player. |
| `INSTIGATOR OWNER` | The owner of the instigator (for example, the player who owns a companion). In single-player OpenHero, this resolves to the local player. |
| `INSTIGATOR COMPANION` | The active companion of the instigator when the instigator is the local player. |
| `PHASE OWNER` | The owner of the active phase instance that contains the script's host object. If the object is not in a phase and the local player is the instigator, this resolves to the local player. |
| `PHASE OWNER GROUP` | The party of the phase owner. In single-player OpenHero, this resolves to the local player when the local player owns the phase. |
| `PHASE OCCUPANTS` | All players currently inside the script's phase instance. In single-player OpenHero, this is the local player when inside the phase, or empty otherwise. |
| `EFFECT TARGET` | The target entity passed in the event's `targets` list (for example, from an ability's `Execute Hydra Hook` effect), falling back to `INSTIGATOR` in `Set Target` when `targets` is empty. |
| `CURRENT` | Used in `Set Facing` to preserve the actor's existing heading without turning. |
| `RAID` | The operation/raid controller scope (used by `Start Raid Event`, `End Raid Event`, and `Apply Raid State`). |

For player-only commands (such as `Teleport To`, `Give Items`, `Take Items`, `Grant Title`, `Morph Apply`, and `Broadcast String From Player`), the command acts on the local player if the actor resolves to the player, resolves to a region or phase occupant list containing the player, or uses the toolbox default actor on an object script instigated by the player.

## 4. Event Lifecycle and Unmodeled Events

### 4.1 Trigger Volumes and Crossings

Room triggers (`\engine\trigger.trg`) have a world position, a yaw angle around the vertical axis, and full extents along their local axes. A point lies inside the trigger when, after rotating its offset from the trigger center by `-yaw`, each local coordinate lies within half of the corresponding extent. Movement must be tested as a line-segment sweep from the previous position to the new position so fast movement cannot skip across a thin volume. A segment that enters and exits a volume in a single step fires `On Enter` followed by `On Exit`.

When a conversation or script modifies a mission variable watched by a volume's `On Enter` condition while the player is already standing inside that volume, the volume re-evaluates `On Enter` so the player does not have to walk out and back in. A group of actions that has already run during this stay does not run again, because the actions themselves often change the state that causes the re-evaluation. Every action block starts at its own `hydActionTime`.

### 4.2 Authoritative Event Table

| Event | Trigger Condition and Timing | Scope |
| --- | --- | --- |
| `On Enter`, `On Exit` | Player, companion, or NPC enters, leaves, or sweeps across a trigger volume, gated by `hydTriggerBlock` audience flags and cooldown. | World / server |
| `On Spawn` | An NPC respawns after dying in view, a script activates its spawner or encounter, or a placeable first appears. | World / server |
| `On Enter Idle` | An NPC enters view at rest, or finishes returning home after combat ends. | World / server |
| `On Exit Idle` | An NPC leaves its idle state to enter combat. Fires immediately before `On Enter Combat` with self and instigator set to the NPC. | World / server |
| `On Enter Combat` | An NPC engages the player or an enemy in combat. | World / server |
| `On Exit Combat`, `On Survive Combat` | An NPC's combat ends while the NPC is still alive. `On Exit Combat` fires first, followed by `On Survive Combat`. | World / server |
| `On Damaged` | An NPC loses health. Fires on the NPC's script and its parent encounter's script with the attacker as instigator. | World / server |
| `On Death` | An NPC's health reaches 0, once per life. Fires on the parent encounter's script and the NPC's own script with the killer as instigator. | World / server |
| `On Encounter Aggro` | The first living member of a scripted encounter engages the player. Fires once per arming with self set to the encounter. | World / server |
| `On Encounter Cleared` | The last living member of a scripted encounter dies. Fires once per arming until a member respawns. | World / server |
| `On Encounter Leashed` | An engaged encounter disengages while at least one member is still alive. | World / server |
| `On Encounter Reset` | A `Reset Encounter` command resets the encounter. | World / server |
| `On Interact` | The player interacts with an NPC (including taxi terminals and vendors). Instigator is the player. | World / server |
| `On Converse` | The player starts a conversation with an NPC, fired before dialogue begins. | World / server |
| `On Use` | The player finishes using a placeable. | World / server |
| `On Loot` | A treasure chest opens or a loot cast finishes on an object. | World / server |
| `On Party Gathered` | Fires immediately after `On Use` on a placeable for a solo player or full party. | World / server |
| `On Arrive Instant`, `On Arrive` | A walking NPC reaches a scripted waypoint. `On Arrive Instant` fires first and `On Arrive` fires second in the same tick, with the waypoint as self and the NPC as instigator. | World / server |
| `On Depart` | A walking NPC departs a waypoint, including after an authored pause. | World / server |
| `On Owner Arrive`, `On Owner Overdue` | On an owned walk path with a wait point, fires when the owner enters the wait radius or when the wait timeout expires. | World / server |
| `On Timer Callback` | A `Set Callback Timer` deadline expires. | World / server |
| `On Timed Run Timer Tick` | A phase timed run started by `Start Phase Timed Run` ticks or reaches its duration. | World / server |
| `On Spinup` | A phase instance opens, fired before `On Enter`. | World / server |
| `On Failure` | A phase gateway refuses entry, or a phase timed run fails. | World / server |
| `On Phase Needs Continue` | The player is ready in an area and the loading screen has faded in. The script that the phase's record names gets it after `On Enter`. | World / server |
| `On Custom`, `On Custom:<state>`, `On Custom:<from>-><to>` | Fired by `Execute Hydra Script` or by dynamic placeable state transitions. | World / server |
| `On Mbn Scan Begin`, `On Mbn Scan End` | Server-side placeable events fired when the player starts and completes a macrobinocular scan (140 m range, line-of-sight and facing check, scan time from `mbnBinocularsDatatablePrototype`). Deferred until macrobinoculars are implemented. | World / server |
| `On Heartbeat`, `On GlobalHeartbeat` | Periodic actor-level (`On Heartbeat`) and area-level (`On GlobalHeartbeat`) ticks. Retail cadence is not stored in archives and is not `hydTriggerReactivateTime`. **Explicit inference:** OpenHero may tick these at a configurable 1.0-second interval while respecting any `hydTriggerBlock` cooldown. | World / server (cadence inferred) |
| `On Perceive` | Server-side NPC perception event fired when an NPC detects a target entering sight/awareness range. Exact retail perception cone and distance are not stored in archives. **Explicit inference:** deferred or approximated using NPC aggro detection range. | World / server (inferred) |
| Warzone `On Arb*` events | Server-side PvP warzone arbiter events: `On ArbGameState`, `On ArbShutDownWarzone`, `On ArbTeamAPlayerDeath`, `On ArbTeamBPlayerDeath`, 20 `On ArbControlState:<name>`, 34 `On ArbCounter:<name>`, 6 `On ArbScore:<name>`, and 6 `On ArbTimer:<name>`. Explicitly out of scope until warzone game mode exists. | World / server (out of scope) |

Missions, achievements, conversations, and abilities also invoke Hydra hooks:

- Missions invoke their linked Hydra hooks on grant, step start, objective increment, step success, failure, abandon, and completion. A run-once hook (`qstHydraRunOnce`) runs once per attempt and resets if the mission is abandoned and retaken.
- Achievements invoke `achRelatedHydraScript` when earned.
- Conversations run immediate line hooks when a line plays and deferred hooks when the conversation ends.
- Abilities with the `Execute Hydra Hook` effect action invoke the named script and hook with the ability target in `targets`.

## 5. Conditions

All 26 named conditions plus comparison operators (`==`, `!=`, `<`, `>`, `<=`, `>=`) and counter comparisons (`Is Counter ==`, `!=`, `>=`, `<=`, `>`, `<`) are specified below.

| Condition | Actor | Argument Format | Semantics |
| --- | --- | --- | --- |
| `==`, `!=`, `<`, `>`, `<=`, `>=` | Variable or local | Literal int, bool, string, or variable name | Compares mission variable (types 6, 12, 21, 36) or script-local counter against literal or another variable. String variables compare text for `==` and `!=`. |
| `Is Counter ==` (and `!=`, `>=`, `<=`, `>`, `<`) | Counter variable | Integer | Compares per-session counter value (default 0) against integer. |
| `Has Ability` | Player | `abl.*` FQN | True if the player has learned the ability or carries it as a passive. |
| `Has Active Companion Character` | Player | `true` / `false` | True if whether a companion is currently summoned matches the boolean. |
| `Has Contact` | Player | `nco.*` FQN | True if the player has unlocked the named companion contact. |
| `Has Effect` | Player or NPC | `abl.*` or `eff.*` FQN | True if the named ability or any effect it applies is currently active on the actor. |
| `Has Item` | Player | `itm.*` FQN | True if the player carries the item in inventory or wears it equipped. |
| `Has Item Equipped` | Player | `itm.*` FQN | True if the player currently wears the named item in an equipment slot. |
| `Has Max Alive` | Encounter variable | `true` / `false` | True if whether the encounter's living member count has reached its prototype's `spnEncounterMaxAlive` matches the boolean. |
| `Has Tag` | Player or NPC | `tag.*` FQN | True if any active effect or actor tag on the actor matches the tag. |
| `Is Active` | Object or spawner | `true` / `false` | True if whether the target spawner, encounter, placeable, or living NPC is active matches the boolean. |
| `Is Class` | Player | Class token (e.g. `jedi_knight`) | True if the player's origin class matches `class.pc.<token>`. |
| `Is Current Faction` | Player | Faction token (`Republic`, `Empire`, etc.) | True if the player's active combat faction matches the named faction. |
| `Is Encounter Cleared` | Encounter variable | `true` / `false` | True if whether the encounter completed its clear transition matches the boolean. |
| `Is Faction` | Player or NPC | Faction token | True if the player's origin faction (or NPC's faction) matches the named faction. |
| `Is Gender` | Player | `Male` / `Female` | True if the player's character gender matches. |
| `Is Grouped` | Player | `true` / `false` | True if whether the player is in a party matches the boolean. Always false in solo play. |
| `Is In Combat` | Player or NPC | `true` / `false` | True if whether the actor is engaged in combat matches the boolean. |
| `Is In Conversation` | Player | `true` / `false` | True if whether the player is currently in an active conversation matches the boolean. |
| `Is In State` | Placeable or object | State name (case-insensitive) | True if the object's current dynamic state (or authored default state) matches. |
| `Is In Trigger` | Player, NPC, or point | Trigger variable key or room instance id | True if the actor's current position lies inside the named trigger volume (and the volume is visible in the current phase). |
| `Is Level` | Player | Integer level | True if the player's level is greater than or equal to the specified level. |
| `Is Morphed` | Player | `true` / `false` | True if whether the player currently has an active morph matches the boolean. |
| `Is Nightmare Mode` | Player / instance | `true` / `false` | True if whether the instance difficulty is Nightmare Mode matches the boolean. Always false in story mode. |
| `Is Not Enemy` | NPC or player | `INSTIGATOR` or `PHASE OWNER` | True if the actor is friendly or neutral to the named character, false if hostile. |
| `Is Object` | Object | Asset basename (case-insensitive, without extension) | True if the placed object's asset basename matches the value. |
| `Is On Planet` | Player / area | Planet alias | True if the current area belongs to the named planet. |
| `Is Phase Owner` | Player or object | `true` / `false` | True if whether the actor is the owner of the current phase matches the boolean. |
| `Passes Conditional` | Player | `cnd.*` FQN | Evaluates the referenced `cnd.*` conditional record tree (supporting `And`, `Or`, `Xor`, `Negate`, and nested conditionals up to depth 16). |
| `Is Achievement Complete` | Player | `ach.*` FQN | True if the player has completed the named achievement. |
| `Is Body Type` | Player | `Agile`, `Fat`, `Athletic`, or `Strong` | True if the player's body type matches. |
| `Is Dark`, `Is Light` | Player | `true` / `false` | True if the player's Force alignment matches dark or light side. |
| `Is Alien` | Player | `true` / `false` | True if the player's species is non-human. |
| `Is Enemy` | NPC or player | `INSTIGATOR`, `PHASE OWNER`, or `OBJECT SELF` | Inverse of `Is Not Enemy`; true if hostile. |
| `Is Attack Wave` | NPC / encounter | Integer wave index | True if the encounter is currently on the specified attack wave. |
| `Is Waiting For Owner` | NPC | `true` / `false` | True if the NPC is currently paused at a walk-path owner wait point. |
| `Is Event Active`, `Is Raid State Applied`, `Is Raid Event Active`, `Has Stronghold Key` | Player / world | Event/state/key token | World event, raid state, and stronghold access checks (deferred where the corresponding subsystem is absent). |
| Warzone conditions (`Is Game State ==`/`!=`/`>=`/`<=`, `Is Team ==`, `Is Control State ==`/`!=`, `Is Score ==`/`!=`/`>=`/`<=`, `Is Match Type`/`==`/`!=`/`Ranked`, `Is Warzone Timer >`/`<`) | Warzone arbiter/score/timer | Integer or warzone enum token | Warzone match state checks (out of scope until warzone mode exists). |

## 6. Presentation Commands

In the retail client, these 40 commands are executed client-side by the Hydra presentation command handler. In single-player OpenHero, the Hydra runner enqueues typed commands for the viewer's audio, FX, animation, camera, fade, movement, visibility, and UI subsystems.

| Command | Argument Format | Semantics |
| --- | --- | --- |
| `Start Looping Sound` | Wwise event name | Starts a looping sound attached to the target actor. |
| `Stop Looping Sound` | Wwise event name (or empty) | Stops the named looping sound (or all looping sounds) on the target actor. |
| `Play SFX` | Wwise event name | Plays a one-shot spatial sound effect at the target actor's position. |
| `Play SFX From Camera` | Wwise event name | Plays a one-shot non-spatial sound effect at the camera. |
| `Play Music` | Music key from `utlHydraMusicEventsMap` | Plays the mapped Hydra music event with its authored duration and priority. |
| `Play VFX` | FX spec path (e.g. `worlddesign/explosions/...`) or numeric FX id | Spawns a visual effect on the target actor (supports `AttachToCamera` and ambient flags). |
| `Play Targeted VFX` | FX spec path or numeric FX id | Spawns a targeted visual effect from the target actor to its `Set Target` actor or the instigator. |
| `Stop Character VFX` | FX spec path or `All` | Stops the named active visual effect (or all active effects) on the target actor. |
| `Play Appearance` | Appearance / `epp.*` spec name | Plays an appearance effect package on the target actor. |
| `Play Animation` | Display name or action key | Plays an animation looked up in `hydAnimations` / `hydAnimationByDisplayName`, or applies `mood.`, `bodymood.`, `cineaction.`, `posture.`, or `SetIdlePose` directives. |
| `Play Class Animation` | Animation key | Plays the class-specific variant of the named animation on the target actor. |
| `Play WeaponType Animation` | Animation key | Plays the weapon-type-prefixed (`wt_<weapon>_<key>`) animation on the target actor. |
| `Queue Animation` | Display name or action key | Queues an animation to play after the actor's current animation finishes. |
| `Pop Weapon Out` | Weapon slot token (`PRIMARY MELEE`, `PRIMARY RANGED`, `ALL`, or empty) | Draws the actor's equipped weapon into ready stance. |
| `Pop Weapon In` | Weapon slot token (`PRIMARY MELEE`, `PRIMARY RANGED`, `ALL`, or empty) | Stows the actor's weapon. |
| `Play Camera Shake` | Preset name (`heavy`, `bump`, `shake_heavy_50`, etc.) or magnitude/duration | Triggers a camera shake effect on the player camera. |
| `Fade to Black` | Duration in seconds (or `Instant` / `0`) | Fades the screen to opaque black over the specified duration. |
| `Fade from Black` | Duration in seconds (or `Instant` / `0`) | Fades the screen from black back to transparent over the specified duration. |
| `Fade to Color` | Duration (or `Instant`) in `hydValue`, color in `hydOptions` | Fades the screen to the specified RGB color over the specified duration. |
| `Fade from Color` | Duration (or `Instant`) in `hydValue`, color in `hydOptions` | Fades the screen from the current color back to transparent over the specified duration. |
| `Fade to Overlay` | Duration (or `Instant`) in `hydValue`, overlay name in `hydOptions` | Fades in a named screen overlay graphic over the specified duration. |
| `Fade from Overlay` | Duration (or `Instant`) in `hydValue`, overlay name in `hydOptions` | Fades out the named screen overlay graphic over the specified duration. |
| `Override Fade Timeout` | Duration in seconds | Overrides the safety timeout after which a held fade automatically recovers. |
| `Broadcast String` | String-table index in `hydValue` + table in `hydOptions`, or `str.*` / literal text | Displays a center-screen system banner message to the player. |
| `Debug Broadcast String` | Message text | Displays a debug system message prefixed with `[Hydra Debug]: `. |
| `Show Taxi UI` | Taxi node `tax.*` FQN (or empty) | Opens the planetary taxi map UI for the player. |
| `Show GUI Dialog` | Dialog string/id keys in `hydOptionStringValues` / `hydOptionIdValues` and `hydOptions` | Displays a modal confirmation dialog (accept / decline). |
| `Show GUI Info Popup` | Info string id or text | Displays an informational modal popup. |
| `Open GUI` | Window enum token (e.g. `effActionGUIHangar`, `effActionGUICompanionsAndContacts`) | Opens the named interface window. |
| `Show Tutorial` | `tutTutorialEvent_*` enum token | Displays the named tutorial popup. |
| `Show Ability Tutorial Notification` | Ability tutorial key (or empty) | Displays an ability-specific tutorial notification. |
| `Show Credits` | `crdCreditsScreen_*` enum token | Launches the game credits sequence. |
| `Set Game Option` | Option key in `hydValue` (e.g. `GUI_EnableSubtitles`) + value in `hydOptions` | Sets a client game option. |
| `Walk To` | Variable key or map-note id | Moves the target actor at walking speed to the resolved destination point. |
| `Run To` | Variable key or map-note id | Moves the target actor at running speed to the resolved destination point. |
| `Set Visible` | `true` / `false` (or `on` / `off`) | Shows or hides the target actor's visual model. |
| `Set Dyn Piece Visible` | 1-based piece index (or `ActualName`) | Shows the named sub-piece on a dynamic placeable (`dyn.*`). |
| `Set Dyn Piece Invisible` | 1-based piece index (or `ActualName`) | Hides the named sub-piece on a dynamic placeable (`dyn.*`). |
| `Space Combat VO Line` | VO line key | Plays a voice-over line in space rail-shooter mode. Explicitly out of scope until space combat exists. |
| `Space Combat Change Spacedust` | Spacedust parameter | Changes starfield dust speed/style in space rail-shooter mode. Explicitly out of scope until space combat exists. |

### 6.1 Staged Scenes of Spawners

A spawner can give its NPC a script. 5,654 spawners of the game have one, and there are 3,833 different scripts. Each row of a spawner names its own script.

OpenHero runs only the groups of these scripts that stage a scene. Such a group uses no commands other than `Set Target`, `Play Appearance`, `Set Callback Timer`, `Wait` and `Clear Actions`, and no condition other than `Is In Combat`. 501 scripts have such groups. The events `On Spawn`, `On Enter Idle` and `On Timer Callback` start them. All other groups of spawner scripts do not run yet.

- Every NPC has its own timers and targets.
- `Set Target` can name a placed object by the words its author gave it. The script's toolbox links these words to the object's id in the area's room.
- A target can be a placeable without a body. The shot then flies to its place.
- Real combat ends the scene. The scene starts over once the fight has ended.
- Nobody takes damage from a scene.

These points are inferred. A shot at a place aims 1.2 m above the ground. The NPC turns to its target before it plays an appearance. An NPC draws its weapon when the appearance launches a projectile or plays a combat animation. An NPC more than 120 m from the player keeps its timers but plays nothing.

## 7. State Commands

In the retail game, these commands run on the server and mutate world, quest, NPC, inventory, or player state.

| Command | Argument Format | Semantics |
| --- | --- | --- |
| `=`, `+`, `-`, `+=`, `-=` | Numeric literal, boolean, or string | Assigns, adds, or subtracts on a character mission variable (types 6, 12, 21, 36) or a script-local variable. Type-21 string variables store text when assigned a non-numeric string. |
| `Wait` | Non-negative float (seconds) | Delays all following commands in the current action block by the given duration. |
| `Set Callback Timer` | Non-negative float (seconds) | Arms an `On Timer Callback` event on the target actor at `now + block_delay + seconds`. |
| `Clear All Callback Timers` | (empty) | Cancels all pending `On Timer Callback` timers for the target actor without cancelling `Wait`-delayed block commands. |
| `Clear Actions` | (empty) | Cancels all pending callback timers and `Wait`-delayed commands for the target actor and clears its `Set Target` binding. |
| `Execute Hydra Script` | `<hyd_fqn>` or `<hyd_fqn>:<custom>` | Runs `On Custom` or `On Custom:<custom>` on the named script with the command's target actor as `self`, propagating `instigator`, `phase_owner`, and `targets` (depth cap 64, cascade cap 1024). |
| `Set State` | State name | Sets the target dynamic placeable's state and fires `On Custom:<prev>-><state>` and `On Custom:<state>`. |
| `Set Dynamic Placeable State` | State name | Same as `Set State` for dynamic placeables. |
| `Transition to State` | State name | Requests a state transition at the enclosing block's `hydActionTime` offset and fires transition hooks. |
| `Reset Placeable` | (empty) | Clears the placeable's overridden state and restores its authored default state. |
| `Set Active` | `true` / `false` | Activates or deactivates a spawner, encounter, placeable, or trigger volume (loading dormant encounter members when activated). |
| `Set Active and Owned` | `INSTIGATOR`, `INSTIGATOR GROUP`, `PHASE OWNER`, `PHASE OWNER GROUP` | Activates the target spawner or encounter and binds ownership to the named actor/group. |
| `Reset Encounter` | (empty) | Respawns all members of the target encounter and fires `On Encounter Reset`. |
| `Deactivate Dispensed Encounter` | (empty) | Deactivates the target dispensed encounter (equivalent to `Set Active false`). **Explicit inference:** whether retail also clears a separate dispensed flag is unverified. |
| `Set Attack Wave` | Wave identifier | Advances or spawns a scripted encounter attack wave. **Explicit inference:** retail wave table mapping is unverified; OpenHero records the wave state and notifies encounter systems. |
| `Set Target` | `OBJECT SELF`, `SELF`, `INSTIGATOR`, `EFFECT TARGET`, or NPC/slot name | Sets the target actor's current target for subsequent `Use Ability`, `Execute Ability`, `Area Cast`, and `Play Targeted VFX` commands. |
| `Use Ability`, `Execute Ability`, `Area Cast` | `abl.*` FQN | Casts the named ability from the target actor onto its `Set Target` target (or `instigator`). Positive threat provokes the target NPC into combat. |
| `Set Facing` | `CURRENT`, `OBJECT SELF`, `SELF`, `INSTIGATOR`, or NPC/slot name | Turns the target NPC to face the resolved target position. `CURRENT` leaves the heading unchanged. |
| `Set Faction` | Faction token (`Republic`, `Empire`, `hostile1`, `friendly`, `neutral`, etc.) | Overrides the target NPC's combat faction and attitude. |
| `Use Move Point` | The move point's own number (default 1) | Moves each member NPC of the target spawner or encounter to its own child `\engine\move_point.spn_mov` that carries this number. |
| `Use Walk Path` | `pth.*` prototype FQN | Starts the target NPC walking the nearest area path matching the prototype at pace `0.7`, firing `On Arrive Instant`, `On Arrive`, `On Depart`, and owner wait events at scripted waypoints. |
| `Pause Walk Path` | (empty) | Pauses the target NPC's active walk path at its current position. |
| `Resume Walk Path` | (empty) | Resumes a paused walk path toward its next waypoint. |
| `Clear Walk Path` | (empty) | Clears the target NPC's active walk path so no further waypoint events fire. |
| `Teleport To` | Variable key (map note, worldbuild, or object) or raw map-note id | Teleports the player to the resolved world position within the current area. |
| `Travel To` | Area id or area name | Travels the player to the destination area's `Arrival` path (or starter arrival). |
| `Travel to via Path` | `<area>;<path_name>` or `<area>` | Travels the player to the first point of `<path_name>` in `<area>`, adopting its heading. |
| `Move To Checkpoint` | Checkpoint map-note template name | Moves the player to the matching checkpoint map note and its heading. |
| `Forbid Quick Travel` | `true` / `false` | Enables or clears the player's quick-travel lock (`chrQuickTravelForbidden`). |
| `Discover Bindpoint` | Bindpoint name or id | Marks the named quick-travel bindpoint discovered for the player. |
| `Unlock Taxi Destination` | Taxi destination name or id | Unlocks the named planetary taxi destination for the player. |
| `Set Area Explored` | Map area / fog-of-war id | Reveals the named map exploration region. |
| `Set Area Unexplored` | Map area / fog-of-war id | Hides the named map exploration region. |
| `Set Quest State` | Hook variable key or hook id (mission ref optionally in `hydOptionIdValues`) | Credits matching active mission objectives or selects a mission choice branch. |
| `Set Quest Granted` | `qst.*` FQN | Grants the named mission to the player if eligible. |
| `Set Quest Failed` | `qst.*` FQN | Fails and removes the named mission from the player's active journal. |
| `Set Quest Removed` | `qst.*` FQN | Removes the named mission from the player's active journal. |
| `Give Quest Item` | Short name matching a type-36 variable | Grants one unit of the mission item named by the script's type-36 variable. |
| `Take Quest Item` | Short name matching a type-36 variable | Removes one unit of the mission item from mission inventory or bag. |
| `Send Mail` | Letter record name (`mail.*`) | Delivers the letter to the player's mailbox once, after the letter's own delay and with its credits and items. The client files hold the text, but not which text belongs to the letter name, and not the delay, the credits or the items. The list in `data/quests/letters.txt` holds these. It comes from Jedipedia, with permission. |
| `Give Items` | Item label (count in `hydOptionIntValues`, fallback `hydOptions`, else 1) | Adds the resolved item (from a type-8 variable matching the label) and count to the player's bag. |
| `Take Items` | Item label (count in `hydOptionIntValues`, fallback `hydOptions`, else 1) | Removes the resolved item and count from the player's bag. |
| `Grant Codex` | `cdx.*` FQN | Grants the codex entry (or claims the datacron) once per character. |
| `Grant Title` | Title id (integer) | Grants the named character title to the player. |
| `Play Conversation` | `cnv.*` FQN | Starts the named conversation on the resolved actor. |
| `Play Ambush Conversation` | `cnv.*` FQN | Starts an ambush conversation on the resolved actor or encounter member. |
| `Play Transmission` | Type-19 transmission variable name (`cnv.<proto>.<line>`) | Plays a one-sided holocom transmission in the corner panel for the player. |
| `Play Ambient` | Type-13 ambient line variable name (`cnv.<proto>.<line>`) | Plays an ambient NPC chatter conversation spoken by the target NPC for the instigating player. The name's last part, in capitals and hashed with 64-bit FNV-1a, is the ambient tag of the conversation node the talk starts at. The nodes that follow it are said in turn, each by its own speaker, with voice and face. |
| `Play Ambient CC` | Ambient conversation name | Triggers companion point-of-interest ambient chatter on the instigating companion. |
| `Play Bark` | Bark kind token (e.g. `bark_ai_enemy_spotted`) | Triggers an NPC or companion voice bark. **Explicit inference:** retail wire delivery is unverified; OpenHero routes it to the audio/bark queue. |
| `Morph Apply` | Morph spec name | Applies a visual transformation morph to the player. |
| `Morph Remove` | (empty) | Removes the player's active transformation morph. |
| `Start Phase Timed Run` | Timed run spec id (integer) | Starts a timed run clock in the active phase instance; emits `On Timed Run Timer Tick` and `On Failure` on expiry. |
| `Broadcast String From Player` | `str.*` key or text | Sends a system broadcast message attributed to the player. **Explicit inference:** whether retail attaches the player node as the message source is unverified. |
| `Set Counter` | Integer | Sets the session counter keyed by the target counter variable (type 32). |
| `Add Counter` | Integer delta | Adds the signed delta to the session counter keyed by the target counter variable (type 32). |
| `Contact Add`, `Contact Add At Status`, `Contact Set Status`, `Contact Summon`, `Contact Summon Active`, `Dismiss Companion`, `Delete Companion`, `Contact Modify Influence`, `Contact Set Influence Level`, `Contact Set Role` | Contact `nco.*`, status, role, or influence delta (with contact FQN in `hydOptions` when the value holds status/amount) | Manages companion contacts, summoning, dismissal, combat roles, and influence ranks. |
| `Disable Wnkavator` | 1-based floor index | Disables the specified floor button in the elevator/shuttle panel opened by the current `On Use` event. |
| `Achievement Event`, `Take Taxi Route`, `Queue Taxi Route`, `Lock Taxi Destination`, `Unlock Additional Advanced Class`, `Force Leash`, `Wait For Owner`, `Set Owner`, `Set MedCenter Enable`, `Toggle Exhaustion Volume`, `Roll Loot Package`, `Remove Active Morph`, `Grant Mount`, `Bind to Mapnote`, `Force Bind to Mapnote`, `Jump to Medcenter`, `Space Combat Encounter` | Event/mail/route/style/encounter/mapnote name or id | Auxiliary server-side commands observed in the live census for achievements, mail, taxi queues, leashing, medcenters, exhaustion volumes, loot rolls, morph removal, mounts, mapnote binds, and space encounters. |

## 8. Explicit Inferences and Out-of-Scope Subsystems

The following items could not be verified directly from live archives or captures and are documented explicitly.

1. **`On Heartbeat` and `On GlobalHeartbeat` cadence**: The live archives do not store a period for these events, and `hydTriggerReactivateTime` is a trigger cooldown rather than a heartbeat interval. Any periodic interval (such as 1.0 second) is an explicit inference.
2. **`On Perceive` perception model**: The exact perception cone, sight-check cadence, and eligibility rules are server-side and absent from the archives.
3. **`Play Bark` delivery**: No retail capture records the wire format for `Play Bark`; routing it through OpenHero's audio/bark queue is an explicit inference.
4. **`Deactivate Dispensed Encounter` dispensed flag**: It deactivates the encounter like `Set Active false`, but whether retail also clears a separate dispensed flag is unverified.
5. **`Set Attack Wave` wave tables**: The server-side wave spawn table is not present in the client archives.
6. **`Broadcast String From Player` source attribution**: Whether retail carries the player node as the message source is unverified.
7. **Out-of-scope game modes**: Warzone `On Arb*` events, `Space Combat VO Line`, `Space Combat Change Spacedust`, `Space Combat Encounter` (space missions), and `On Mbn Scan Begin`/`End` (macrobinoculars) are documented for completeness but depend on game modes that do not yet exist in OpenHero.
