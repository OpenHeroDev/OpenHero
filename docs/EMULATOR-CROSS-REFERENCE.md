# Server Emulator Cross-Reference

This document records file formats, GOM fields and game behavior that the third-party server emulator at `https://gitlab.com/lgdolman/swtor-dx12-emu` describes, and that matter to OpenHero. The review was done on 2026-12-09 against the emulator's commit `9e147c3`.

The emulator has no license file. OpenHero uses it only as a source of facts. No emulator code is copied or ported. Each fact below says whether we checked it against our own install.

## 1. How to read this document

Each fact carries one of four labels.

- **Verified** means we checked the fact against our own install during this review.
- **Consistent** means the fact agrees with our install but was not fully tested. An example is a field id that exists in our `client.gom` schema but whose meaning we have not traced.
- **Emulator only** means the fact comes from the emulator alone.
- **Captured** means the emulator measured the fact from retail play sessions. The client data does not hold these values, so we cannot check them.

The emulator was built against the same client data as our install. Both have 726,494 GOM objects, and the emulator's target client executable matches ours byte for byte.

The checks used `tor gom --show` record dumps, our field census in `docs/census/fields-by-kind.txt`, our extracted `client.gom` and `scriptdef.list`, and a new SCPT parser written for this review that walked every compiled script in our install.

## 2. Compiled HeroScript containers (SCPT)

### 2.1 Where they are

Each compiled script lives at `/resources/systemgenerated/compilednative/<script id in decimal>`. **Verified.**

OpenHero currently builds the path `compilednative/<script id in hex>.scpt` in two places. One is the `tor scpt 0x…` form in `crates/cli/src/main.rs`. The other is the test `decodes_live_scpt_vfx_and_camera_shake_scripts` in `crates/swtor_world/src/fx.rs`. That path does not exist in the archives. The test skips any script it cannot read, so it has been passing without checking anything.

`scriptdef.list` names 1,196 script ids. 1,195 of them have a file in our archives. The id `0xd000ff835ab130eb` has no file.

### 2.2 Header

The header is 37 bytes, and all of its integers are little-endian. **Verified** for every value across all 1,195 files.

| Offset | Type | Meaning |
| --- | --- | --- |
| `0x00` | 4 bytes | The magic `SCPT`. |
| `0x04` | u16 | The content version, which is always 6. |
| `0x06` | u16 | The transport version, which is always 5. |
| `0x08` | u64 | An unknown value, which is always 1. |
| `0x10` | u64 | The script id, of the form `0xD000…`. |
| `0x18` | u8 | The encrypted flag, which is always 1. |
| `0x19` | u64 | The platform. The value 2 means x86-64 native code, and every file has 2. |
| `0x21` | u32 | The body length. It always equals the file size minus 37. |
| `0x25` | bytes | The body. |

The format allows several platform records, each with its own platform and body. The client uses the record whose platform is 2. Every file in our install has exactly one record. **Emulator only** for the multi-record rule.

The body is encrypted with `body[j] ^= (0x43 + 11 * j) & 0xFF`, where `j` counts from 0 at the start of the body. The same operation decrypts it. **Verified.**

### 2.3 Packed values

The decrypted body is a GOM packed stream. **Verified.**

- An unsigned value is one byte when that byte is below `0xC0`. A first byte from `0xC8` to `0xCF` is followed by `b - 0xC7` more bytes, read big-endian. So `0xCB` means 4 bytes follow and `0xCF` means 8 bytes follow.
- A signed value reads like an unsigned value, with two additions. A first byte from `0xC0` to `0xC7` is followed by `b - 0xBF` big-endian bytes, and the value is their negation. A first byte of `0xD0` means the most negative 64-bit value.
- A string and a blob are each an unsigned length followed by that many bytes.
- The byte `0xD1` begins an object, and `0xD3` ends one.

### 2.4 Body sections

The body holds these sections in this order. **Verified.** All 1,195 files parse from the first byte to the final `0xD3` with no bytes left over.

1. An unsigned string count, then that many strings. These are the script's string constants.
2. An unsigned name-hash count, then that many unsigned 32-bit hashes. An unencrypted file would follow each hash with its name, but every file in our install is encrypted, so no names appear.
3. The context block. It is `0xD1`, then an unsigned value that must be 3, then an unsigned count, then that many pairs of a type descriptor and a value, then `0xD3`.
4. An unsigned type count, then that many type descriptors.
5. An unsigned signature count. Each signature is an unsigned argument count followed by that many pairs of an unsigned direction and an unsigned type index. The first pair is the return type.
6. An unsigned import count. Each import is an unsigned index into the name-hash table and an unsigned signature index.
7. An unsigned field count. Each field is an unsigned name index, an unsigned type index and an unsigned value offset.
8. A second unsigned field count. Each entry is an unsigned name index and an unsigned type index.
9. An unsigned channel count, then that many unsigned channel ids.
10. An unsigned configuration-variable count, then that many unsigned ids.
11. Four unsigned values. They are the total code size, the code section count, the total data size and the data section count.
12. One record for each code section and then for each data section. Each record is an unsigned has-data flag and an unsigned alignment. A section with data is followed by a blob. A section without data is followed by an unsigned size, and the section is filled with zeros. The alignment is a power of two from 1 to 4096.
13. The symbol table. Each symbol begins with an unsigned kind, and a kind of 0 ends the table. Symbols are numbered in the order they appear.
    - Kind 1 is a section address. It has an unsigned section and an unsigned offset.
    - Kind 2 is a function in this script. It has an unsigned name index, an unsigned section and an unsigned offset.
    - Kind 3 is a second entry point for a function. It has the same fields as kind 2.
    - Kind 4 is the address of a string constant's slot. It has an unsigned string index.
    - Kind 5 is a call to another script's method, bound when the script loads. It has an unsigned name index and an unsigned import index.
    - Kind 6 is an engine function looked up by name hash. It has an unsigned name index.
    - Kind 7 is a runtime helper looked up by name hash. It has an unsigned name index.
14. The relocation table. Each relocation is a signed symbol index, then an unsigned type, an unsigned section, an unsigned offset and an unsigned addend. A symbol index of -1 ends the table. The relocation is applied at the given offset in the given section, using the symbol's address and the addend. Type 1 is the ELF `R_X86_64_64` relocation, which adds the symbol address and the addend to a 64-bit value. The emulator also lists types 2, 10 and 11, which are `R_X86_64_PC32`, `R_X86_64_32` and `R_X86_64_32S`, but our install uses only type 1.
15. An unsigned function count. Each function is an unsigned name index, an unsigned signature index, an unsigned line and an unsigned flags value.
16. An unsigned line count, then that many unsigned line numbers.
17. An unsigned field-access count. Each entry is an unsigned class id and an unsigned field id.
18. One final `0xD3` byte.

Totals across the 1,195 scripts:

| Item | Count |
| --- | ---: |
| String constants | 11,305 |
| Context entries | 5,246 |
| Imports | 38,807 |
| Functions | 25,151 |
| Kind 1 symbols | 859 |
| Kind 2 symbols | 25,151 |
| Kind 3 symbols | 25,151 |
| Kind 4 symbols | 10,424 |
| Kind 5 symbols | 6,473 |
| Kind 6 symbols | 33,448 |
| Kind 7 symbols | 144 |
| Type 1 relocations | 349,573 |
| Relocations of any other type | 0 |

In every script, the kind 2 count, the kind 3 count and the function count are equal.

Every relocation targets a symbol, so a reader can name every call without running the code. The emulator found no computed jumps and no self-modifying code. **Emulator only.**

### 2.5 Type descriptors

A type descriptor is `0xD1`, an unsigned 0, an unsigned type number, a payload, and `0xD3`. **Verified**, because every descriptor in our install parses with these rules.

- Types 5, 9 and 15 carry an unsigned enum or class id.
- Type 7, a list, carries one element descriptor.
- Type 8, a lookup list, carries a key descriptor and then a value descriptor.
- Type 23, a function prototype, carries a signed direction, a return descriptor, an unsigned argument count, and then a signed direction and a descriptor for each argument.
- Types 24 and 25 carry an unsigned count and then that many descriptors.
- Types 11, 12 and 13 are invalid. All other types carry no payload.

### 2.6 Values

Values use the same encoding in the context block and in script RPC arguments. **Verified** for tags 1, 2, 3, 4, 5, 6, 7, 8, 9, 15, 18 and 20, because those are the tags that appear in our install's context blocks. The other tags are **emulator only**.

| Tag | Type | Encoding |
| --- | --- | --- |
| 1 | id | An unsigned value. |
| 2 | integer | A signed value. |
| 3 | boolean | One raw byte, 0 or 1. |
| 4 | float | Four raw little-endian bytes. |
| 5 | enum | An unsigned enum value index. |
| 6 | string | An unsigned length and the bytes. |
| 7 | list | An unsigned element type, an unsigned counter, an unsigned count, and then the values. |
| 8 | lookup list | An unsigned key type, an unsigned value type, an unsigned counter, an unsigned count, and then key and value pairs. |
| 9 | class | An unsigned counter and an unsigned count. Each field then has a signed field-id delta, an unsigned field type and a value. The first delta is added to 0, and each later delta is added to the previous field id. |
| 10 | unsupported | The client refuses this tag. |
| 14, 16, 19 | references | An unsigned value. |
| 15 | node or class reference | An unsigned 64-bit id. |
| 17 | object reference | Never seen in data. |
| 18 | vector3 | Three raw little-endian floats. |
| 20 | time interval | A signed value. |
| 21 | datetime | A signed value. The value 0 means the default `0x894e001db00`. |
| 22 | blob | An unsigned length and the bytes. |
| 23 | function reference | Two unsigned values. |
| 24 | tuple | An unsigned counter and an unsigned count. Each element then has an unsigned type and a value. |
| 25 | unsupported | The client refuses this tag. |

The counter in lists, lookup lists, classes and tuples is a capacity count. A reader can ignore it.

### 2.7 Name hashes

A name hash is the 32-bit FNV-1a hash of the upper-cased name, with offset basis `0x811c9dc5` and prime `0x01000193`. **Consistent.** OpenHero's `fnv1a_upper` already uses this rule. The emulator confirmed it on 291 string constants that match entries in the name-hash tables. The engine's C runtime math functions are the exception. They are keyed by the hash of the lower-case name, for example `sqrt`, `sqrtf`, `sin`, `pow`, `round`, `trunc` and `log10f`.

### 2.8 Script calling convention

The compiled code follows the Windows x64 calling convention. A script calls an engine function by loading the function's address from a type 1 relocation into a register and then calling that register. When such a call takes an index argument, the index points into the calling script's own type table or import table. A function's return value comes back in a general register for most scalar types, in the low byte for a boolean, in a floating-point register for a float, and through an output pointer for strings, lists, lookup lists, classes, references and vectors. **Emulator only.**

## 3. Script RPC messages

OpenHero has no server, but client scripts and the Flash interface still send requests that a server would normally answer. A single-player host has to answer them locally. These messages are the interface. **Emulator only** except where marked.

### 3.1 Payload

A script RPC payload is a packed stream with three parts.

1. The fixed value `0xEFE198010CE83B4D`, as a packed u64.
2. The wire id, as a packed signed value. The wire id is the target XOR `0x8AE555402414F676`.
3. For each argument, one type tag byte followed by the value, using the encoding in section 2.6.

The target is `(FNV1a32(UPPER(script name)) << 32) | FNV1a32(UPPER(method name))`.

**Verified** for the XOR. All five target and wire-id pairs that the emulator documents satisfy the rule.

| Target | Wire id | Request |
| --- | --- | --- |
| `8e3c86ed9cc1551c` | `04d9d3adb8d5a36a` | Record a tutorial as shown. |
| `8e3c86ed87297559` | `04d9d3ada33d832f` | Mark a tutorial as read. |
| `8e3c86ed1534e422` | `04d9d3ad31201254` | Place an ability on the ground quickbar. |
| `8e3c86ed0dbf0a0b` | `04d9d3ad29abfc7d` | The initialization request. |
| `8e3c86ed2e9262e6` | `04d9d3ad0a869490` | A request from script `d000bc14e8f97004` with arguments vector3, vector3 and datetime. |

Every server method has the high word `0x8E3C86ED`. That word is the hash of a server script name that the client never ships, so the method names are unknown.

### 3.2 Messages

- A client request to the Area uses message `0xF96DCDA6`. Its body is a `u16, u16` header, a little-endian u32 length and the payload. The script picks a band from 1 to 4, but the band is not sent.
- A client request to a node uses message `0x4A76589B`. Its body is a u32 length and the payload.
- A server call to a client script uses Area reply `0x0ADFF9D3`. Its body is a u32 length and the payload. The client finds the script by the high 32 bits of the target and the function by the low 32 bits. The client refuses the call if the function's flags contain any bit of `0x600`. It also refuses an Area call unless the flags contain `0x4`. Every argument tag must equal the declared parameter type or be 0, and the payload must be fully used.
- The node reply message id is unknown.

The emulator counted 145 scripts that build at least one RPC. Those scripts make 538 Area sends and 141 node sends, and 26 RPCs are built but never sent. There are 638 distinct server methods. The client exposes 726 functions that a server may call.

## 4. Hydra scripts

Hydra scripts are the `hyd.*` records. Our install has 34,823 of them. They attach events and commands to Area volumes, phases, placeables, NPCs and encounters. They drive most quest triggers, scene starts, codex grants, NPC barks and placeable state changes.

### 4.1 Fields

| Field id | Name | Meaning | Status |
| --- | --- | --- | --- |
| `40000001e389e2e3` | `hydScriptMap` | A map from event name to event. | Verified |
| `40000001e3c45ddd` | `hydHook` | The event's name, such as "On Enter". | Verified |
| `40000001e52e3b17` | `hydScriptBlocks` | The event's groups, in authored order. | Verified |
| `40000002c13aaad0` | `hydTriggerBlock` | The event's settings. In the sample, its five members are a boolean, a list, a boolean, a float and an enum. Their meanings are unknown. | Verified present |
| `40000001e52e4395` | `hydConditionBlock` | A group's condition. | Verified |
| `40000001e52e42ef` | `hydActionBlocks` | A group's action blocks. | Verified |
| `40000001e9b93dcd` | `hydActionTime` | An action block's delay offset. | Consistent |
| `40000001e534715a` | `hydActions` | An action block's commands. | Consistent |
| `40000001e5346fa0` | `hydAction` | A command's name. | Consistent |
| `40000001e5346faf` | `hydValue` | A command's value. | Consistent |
| `4000001ced10e6a4` | `hydObject` | A command's actor. | Consistent |
| `400000029e1f7013` | `hydConditions` | A flat list of condition terms. | Consistent |
| `400000029e1f7025` | `hydConditionOperator` | The logical operator over the flat terms. | Consistent |
| `40000003b970d7ce` | `hydIgnore` | Marks a condition term as ignored. | Consistent |
| `40000034bc126750` | `hydCompiledConditionList` | A compiled postfix condition program. | Emulator only. This id is not in our schema. |
| `400000057feea290` | `hydConditionWeight` | A group's random-draw weight. | Verified, in 1,960 records |
| `4000001ced10e6a0` | `hydToolbox` | The script's variables. | Verified |
| `40000002080ce2d2` | `hydFQN` | A variable's name. | Verified |
| `40000002080ce2f1` | `hydHintID` | A variable's reference id. | Verified |
| `40000002f21c80b6` | `hydObjectType` | A variable's actor type, from the table in section 4.3. | Verified |
| `4000000a4e63e81c` | `hydScriptFQN` | The script's own id. | Verified |
| `40000043d5fb02d0` | `hydTag` | A variable's tag. | Verified present |
| `4000001ced10e6a5` | `hydCompiledIdList` | A list on each variable. It was empty in the sample. | Verified present |

A Hydra volume placed in an Area has class `0x40000003986e8671`. It names its script in `hydRunScriptProtoId` (`4000002787e87173`) and its position in `hydPosition` (`40000030673318a0`). Both field ids are in our schema. The class id is **emulator only**.

### 4.2 How a script runs

This section is **emulator only**. The record shape matches our dumps.

An event holds groups in authored order. Each group has a condition and a list of action blocks. Each action block has a delay offset and a list of commands. Each command has a name, a value and an actor.

When an event fires, the runtime checks the groups in order. If the first true group has no weight, it runs alone. If it has a weight, every later true group with a positive weight joins a random draw. Each candidate's chance is its weight divided by the total weight of the candidates.

A condition uses its compiled postfix program when it has one. Otherwise it combines the flat term list with the logical operator, after dropping ignored terms. A malformed program counts as unknown.

The program's codes are 3 `!=`, 4 `>`, 5 `>=`, 6 `<`, 7 `<=`, 8 and, 9 or, 10 not (one value), 11 and 12 `==`, and 16, which marks the next token as a number. These were read on 2026-12-26 from the emulator's `dev` branch, and match what OpenHero had already worked out for world scripts. A census of our live install on 2026-12-27 checked all 10,586 conversations (628,371 non-empty streams) and 3,163 non-empty quest condition streams. Conversations use codes 0, 1, 3 through 9, 11, and 12, and quest prerequisites use codes 8, 9, and 10, with zero other small tokens in either set. Sibling conversation branches and quest prerequisites confirm the meanings and left-first operand order of 3 through 7 and 10.

Conditions have three results, which are true, false and unknown. A false term decides an AND even when another term is unknown. A true term decides an OR even when another term is unknown. NOT leaves an unknown result unknown. When the runtime needs a condition result that is still unknown, it stops choosing a group.

The actor reference `0x938fedda5b1f49a8` means self, and `0x96f1065488f8e405` means the instigator. A reference of type 0 with an empty name and an id of 0 also means self.

`Wait` holds back every command after it in the block, including timers. `Set Callback Timer` schedules a callback for the current Area time plus the block's delay offset plus the timer's length. One actor can have several callbacks waiting. `Clear All Callback Timers` cancels all of them, including ones still waiting on their block's delay. Due callbacks run in deadline order. When an actor leaves the player's view, its pending actions are cleared.

`Execute Hydra Script` runs a linked script's event and keeps the instigator and targets. The emulator limits how deep these calls can nest and how many can run in one chain.

### 4.3 Actor types

**Consistent.** Our census shows 28 distinct values of `hydObjectType`, from 2 to 40. The sample record also agrees. Its type 3 variables name `npc.*` records, its type 6 variables name `qst.*` hooks, its type 19 variable names a transmission and its type 20 variable names a conversation.

| Id | Name | Id | Name |
| ---: | --- | ---: | --- |
| 1 | `UNKNOWN` | 21 | `VARIABLE_STRING` |
| 2 | `PLACEABLE` | 22 | `GROUP` |
| 3 | `NPC` | 23 | `QUEST` |
| 4 | `STAGE` | 24 | `TRIGGER` |
| 5 | `PLAYER` | 25 | `ENCOUNTER` |
| 6 | `VARIABLE` | 26 | `PHASE_OWNER` |
| 7 | `SPAWNER` | 27 | `PHASE_OCCUPANTS` |
| 8 | `ITEM` | 28 | `NEAREST_PHASE_OCCUPANT` |
| 9 | `ABILITY` | 29 | `DYN_PLACEABLE` |
| 10 | `MAPNOTE` | 30 | `GYP` |
| 11 | `WORLDBUILD` | 31 | `WZ_ARBITER` |
| 12 | `HOOK` | 32 | `WZ_COUNTER` |
| 13 | `AMBIENT` | 33 | `WZ_CONTROL_STATE` |
| 14 | `OBJECT_SELF` | 34 | `WZ_SCORE` |
| 15 | `INSTIGATOR` | 35 | `WZ_TEAM` |
| 16 | `SPEAKER` | 36 | `VARIABLE_ITEM` |
| 17 | `LISTENER` | 37 | `WZ_TIMER` |
| 18 | `COMPANION` | 38 | `REGION` |
| 19 | `TRANSMISSION` | 39 | `REGION_OCCUPANTS` |
| 20 | `CONVERSATION` | 40 | `DYN_PLACEABLE_ACTUAL` |

### 4.4 Events

The table lists when each event fires. **Emulator only.** The event names are authored strings in the `hyd.*` records.

| Event | When it fires |
| --- | --- |
| `On Enter`, `On Exit` | The player or an ordinary companion enters, leaves or passes through a volume. |
| `On Enter Idle` | An NPC comes into view at rest, or returns home after a fight. Retail repeats it each time the NPC comes back into view, and about 5 seconds after `On Survive Combat`. |
| `On Exit Idle` | The emulator routes this event, but its docs do not describe the source. |
| `On Spawn` | An NPC returns after dying in view, a script activates its spawner or encounter, or a placeable first appears. |
| `On Enter Combat` | An NPC engages the player. |
| `On Exit Combat`, `On Survive Combat` | The NPC's fight ends and the NPC is alive. |
| `On Damaged` | The NPC or its encounter loses health. The damage source is the instigator. |
| `On Death` | The NPC's health reaches 0. It fires once per life. A member's death can also run the encounter's hooks, with the killer as instigator. |
| `On Encounter Cleared` | The last living member of an encounter dies. It fires once per clearing. |
| `On Encounter Aggro` | The first living member of an encounter engages the player. It fires once per arming, and self is the encounter. |
| `On Encounter Reset` | The `Reset Encounter` command resets the encounter. |
| `On Encounter Leashed` | An engaged encounter gives up while some members are still alive. |
| `On Interact` | The player interacts with an NPC, including taxi and vendor requests. |
| `On Converse` | The player starts a conversation. It runs before the dialogue starts. |
| `On Arrive Instant`, `On Arrive` | A walking NPC reaches a path point that names a script. `On Arrive Instant` fires first and `On Arrive` fires in the same tick. The path point is self. |
| `On Depart` | A walking NPC leaves a path point, including after an authored pause. |
| `On Owner Arrive`, `On Owner Overdue` | On a route with an owner, the owner reaches a wait point's radius, or the wait point's deadline passes. |
| `On Spinup` | A phase instance opens. It fires before `On Enter`. |
| `On Failure` | A phase gateway refuses entry. |
| `On Use` | The player finishes using a placeable. |
| `On Loot` | A treasure chest opens, or the default looting cast finishes on the object. |
| `On Party Gathered` | A lone player finishes using a placeable. It fires after `On Use`. |
| `On Timer Callback` | A `Set Callback Timer` delay ends. |
| `On Timed Run Timer Tick` | A timed run started by Hydra reaches its duration in the current phase. |
| `On Phase Needs Continue` | The player is ready and the loading screen has faded in. |
| `On Custom`, `On Custom:<state>`, `On Custom:<from>-><to>` | An object changes state, or `Execute Hydra Script` runs. |

Missions, achievements, conversations and abilities also run Hydra scripts.

- A mission runs its linked scripts when it is granted, when a step starts, when an objective counts up or completes, when a step succeeds, when it fails or is abandoned, and when it completes. A run-once link is recorded after a group is chosen and is reset when the mission is attempted again.
- A newly earned achievement runs the script in `achRelatedHydraScript`.
- A conversation line runs its immediate hooks when it plays. It runs its deferred hooks when the conversation or mission offer completes.
- The ability effect `Execute Hydra Hook` runs a script when an item is used, an effect is applied or an attack lands.

The emulator has no source for these events.

- `On Heartbeat` and `On GlobalHeartbeat`. Their timing rules are unknown, and the trigger cooldown is not the period.
- `On Perceive`. It needs an NPC perception model.
- `On Mbn Scan Begin` and `On Mbn Scan End`. They need the macrobinocular scanner.
- The warzone events. These are `On ArbGameState`, `On ArbShutDownWarzone`, `On ArbTeamAPlayerDeath` and `On ArbTeamBPlayerDeath`. They also include 15 `On ArbControlState:<name>` events and 14 `On ArbCounter:<name>` events, along with the warzone score and match-timer events.
- NPCs crossing volumes.

### 4.5 Commands

The emulator splits commands into presentation commands and state commands. **Emulator only** for the split. In a single-player engine, OpenHero must run both kinds itself.

There are 40 presentation commands: Start Looping Sound, Stop Looping Sound, Play VFX, Play Targeted VFX, Stop Character VFX, Play SFX, Play SFX From Camera, Play WeaponType Animation, Play Class Animation, Play Animation, Queue Animation, Play Appearance, Play Music, Play Camera Shake, Fade to Black, Fade from Black, Fade to Color, Fade from Color, Fade to Overlay, Fade from Overlay, Override Fade Timeout, Pop Weapon Out, Pop Weapon In, Debug Broadcast String, Broadcast String, Show Taxi UI, Show GUI Dialog, Set Dyn Piece Visible, Set Dyn Piece Invisible, Space Combat VO Line, Space Combat Change Spacedust, Open GUI, Show Ability Tutorial Notification, Show Tutorial, Show Credits, Show GUI Info Popup, Set Game Option, Walk To, Run To and Set Visible.

There are 54 state commands: Add Counter, Area Cast, Broadcast String From Player, Clear Actions, Clear All Callback Timers, Clear Walk Path, Deactivate Dispensed Encounter, Discover Bindpoint, Execute Ability, Execute Hydra Script, Forbid Quick Travel, Give Items, Give Quest Item, Grant Codex, Grant Title, Morph Apply, Morph Remove, Pause Walk Path, Play Ambient, Play Ambient CC, Play Ambush Conversation, Play Bark, Play Conversation, Play Transmission, Reset Encounter, Reset Placeable, Resume Walk Path, Set Active, Set Active and Owned, Set Area Explored, Set Area Unexplored, Set Attack Wave, Set Callback Timer, Set Counter, Set Dynamic Placeable State, Set Facing, Set Faction, Set Quest Failed, Set Quest Granted, Set Quest Removed, Set Quest State, Set State, Set Target, Start Phase Timed Run, Take Items, Take Quest Item, Teleport To, Transition to State, Travel to via Path, Unlock Taxi Destination, Use Ability, Use Move Point, Use Walk Path and Wait.

The emulator evaluates 26 conditions: Has Ability, Has Active Companion Character, Has Contact, Has Effect, Has Item, Has Item Equipped, Has Max Alive, Has Tag, Is Active, Is Class, Is Current Faction, Is Encounter Cleared, Is Faction, Is Gender, Is Grouped, Is In Combat, Is In Conversation, Is In State, Is In Trigger, Is Level, Is Morphed, Is Nightmare Mode, Is Object, Is On Planet, Is Phase Owner and Passes Conditional. Any other condition counts as unknown.

The actor selectors are SELF, OBJECT SELF, INSTIGATOR, INSTIGATOR GROUP, PHASE OWNER, PHASE OWNER GROUP, EFFECT TARGET and CURRENT.

`Forbid Quick Travel` with the value true turns on the player's quick-travel lock. The same command with false sets the lock back to its default. Retail does this in the `hearth_stone` `suppress_travel_trigger` volume and in the Jedi Knight class phase. The emulator saw 27 out of 27 such changes in its captures. **Captured.**

### 4.6 Room triggers

A room trigger (`\engine\trigger.trg`) has a position, a yaw and full extents along its local axes. A point is inside the trigger when, after undoing the yaw, it lies within half of each extent. Movement should be tested as a sweep, so that a fast move still counts as crossing a thin volume. **Emulator only.**

A volume trigger has kind 6 and a phase gateway has kind 4. A trigger advances a mission when its group's first command is `Set Quest State` on one of the mission's hooks. That group can also hold presentation commands and at most one `Play Conversation` or `Play Ambush Conversation`. **Emulator only.**

Examples on Hutta:

| Mission stage change | Room trigger | Objective hook |
| --- | --- | --- |
| Stage 1/2 to 1/3 | `hutta_palace_room_3a_back`, instance `0x40000004ed9744ad` | `a58671e7e58b009b` |
| Stage 1/4 to 1/5 | `hutta_palace_room_1b`, phase gateway instance `0x4000000506adb291` | `a58671e7e58b00a6` |

## 5. Conversations

| Field id | Name | Meaning | Status |
| --- | --- | --- | --- |
| `400003d2f6bc02c2` | `cnvConversationId` | The NPC's conversation. | Verified |
| `400003d2f6bc02c1` | `cnvConversationIdOverride` | An override for the conversation. When it is 0, the name in `cnvConversationName` is used. | Consistent |
| `4000000024c97989` | `cnvConversationName` | The conversation's name. | Verified |
| `400000076683c66d` | `cnvTreeDialogNodes_Prototype` | The lines. | Verified |
| `400000076683c66e` | `cnvTreeLinkNodes_Prototype` | The redirect nodes. | Verified |
| `4000000024cd478e` | `cnvLinkTarget` | A redirect's target line. | Verified |
| `4000003550281a20` | `cnvTreeRootNode_Prototype` | The root. Its `cnvChildNodes` list holds the opening lines in order. | Verified |
| `4000000024c978b9` | `cnvChildNodes` | A line's child lines, in order. | Verified |
| `40000000259e02f8` | `cnvIsPcNode` | Marks a player line. | Verified |
| `4000000027bb9cbb` | `cnvIsEmpty` | Marks a player line that plays automatically. | Verified |
| `40000034bc126754` | `cnvConditionCompiled` | A line's condition, as a postfix program. | Verified |
| `40000034bc126752` | `cnvActionExpressionCompiled` | A line's actions. | Verified |
| `400000416428709a` | `cnvNodeQuestHookIds` | On an opening line, a map from mission to objective hooks. | Verified |
| `40000034c45852d0` | `cnvNodeQuestGrants` | Missions the line can start. | Verified |
| `40000034c45852d1` | `cnvNodeQuestEnds` | Missions the line can end. | Verified |
| `40000034b21f4106` | `cnvActionQuest` | The mission a reached line acts on. | Consistent |
| `4000004d0336685a` | `cnvActionHookId` | The hook a reached line fires. | Consistent |
| `4000004553812581` | `cnvType` | The conversation's type. | Verified |

A player line marked `cnvIsEmpty` plays without asking the player. Any other player line becomes a choice. A line with no children ends the conversation. A mission starts or ends only when the player reaches a line whose hook names it. One conversation can end a mission and start the next one. **Emulator only.**

The only kind of line action the emulator supports sets a boolean quest variable. For example, Harkun's line 1016 sets variable `-5514449650402983520` to 1. Other kinds of line actions are unknown.

Conversation force reward types 2 and 3 select the light-side and dark-side reward tables. **Emulator only.**

### 5.1 Holocom calls

A mission objective marked `qstTaskHolocomConversation` (`40000000f61a1708`) calls the player over the holocom. The caller is the NPC named in `qstTaskForceConversationAssociatedObject` (`400000005d551476`). Both fields are **verified** in our census. The interface reads pending calls from `qstHolocomCalls` (`40000000f7523dbe`). The player answers with the ability `abl.holocom.use_holocom`. The caller uses the NPC's template with `chrNpcIsHolocom` set, and the holo stage comes from `cnvHolocomStageTablePrototype` by the player's body type. **Emulator only** for the behavior.

## 6. Missions

| Field id | Name | Meaning | Status |
| --- | --- | --- | --- |
| `4000000505a2a6d3` | `qstBranches` | The mission's branches. | Verified |
| `4000000505a2a6d1` | `qstSteps` | A branch's steps. | Verified |
| `4000000505a2a6d0` | `qstTasks` | A step's objectives. | Verified |
| `4000004164287098` | `qstHookId` | An objective's hook. | Verified |
| `400000496ef4d6a0` | `qstTaskObjects` | An objective's target NPCs, spawners or encounters. | Verified |
| `4000000a731cd8be` | `qstSpawners` | The spawners a step turns on and off. | Verified |
| `400000459584ddaf` | `qstQuestOrder` | The mission's place in the class story. The first mission has order 1. | Verified |
| `40000034bc126755` | `qstReqExpression` | The mission's prerequisite expression. | Consistent |
| `4000000cf86a95d7` | `qstCodexStory` | Four story references for the loading screen. | Verified |
| `4000001036f1a22e` | `chrBgDataClassSpec` | On a background row, the origin class. | Consistent |

- The emulator reads 9,442 mission definitions, of which 605 are class story missions. Our install has 9,463 `qst` records.
- A defeat objective uses the hook `0xf010b9232b059f92`, which is the 64-bit FNV-1a hash of `ON DEATH`. **Verified.**
- A mission's journal key is its record id shifted left by 16 bits. For example, `e000a58671e7e58b` gives `a58671e7e58b0000`. Mission state references in other records use this key. Clearing the low 16 bits of a state reference gives the mission it belongs to. **Emulator only.**
- All eight starting missions share the ON START objective hook `8572565631771144812`, which needs one credit. Granting the mission completes that objective at once, so the journal begins at the next step. **Emulator only.**
- An encounter can hold members in several bands. Integer field `0x7f39e1ff` on a placement gives its band. A solo player gets the band 0 members. **Emulator only.**
- 28 of the 605 class story missions have no complete loading-screen story tuple. **Emulator only.**

The starting planet and first mission for each origin:

| Origin | Starting planet | First mission |
| --- | --- | --- |
| Bounty Hunter | Hutta | The Gauntlet |
| Imperial Agent | Hutta | Claim Your New Identity |
| Sith Inquisitor | Korriban | Of Mind and Matter |
| Sith Warrior | Korriban | Arm Yourself |
| Smuggler | Ord Mantell | Landing Party |
| Trooper | Ord Mantell | Hit the Ground Running |
| Jedi Knight | Tython | Attack of the Flesh Raiders |
| Jedi Consular | Tython | Walk the Path of a Jedi |

## 7. Phases

| Id | Name | Meaning | Status |
| --- | --- | --- | --- |
| `4000000c5fa20568` | `phsNameID` | A phase gate's region. | Verified |
| `4000000a4e63e81d` | `phsConditionalHydraScript` | A phase's Hydra script. | Verified |
| `40000013e6178e85` | `phsHydraLockPass` | A player field. It maps an integer region to a boolean. | Consistent |
| `400000307860fc02` | `phsAccessibleInstancesForQuest` | A player field. It maps an integer region to a map from mission to access. | Consistent |

A phase gate object has class `0x4000000255db91f7`. **Emulator only.**

The client checks two things before it lets the player through a phase gate. **Emulator only.**

1. Client script `d000572625970ee0`, function hash `7b6db804`, checks the gate's phase script first. If that script has an `On Enter` event, the player needs `phsHydraLockPass` to map the gate's region to true. A gate with no script, or a script with no `On Enter` event, passes this check.
2. Client script `d00090ff2349e42a`, function hash `a37033a2`, checks `phsAccessibleInstancesForQuest`. That field comes from the regions that the player's active mission steps grant.

The host should set a region's `phsHydraLockPass` entry from the condition of the phase script's `On Enter` event. A refused entry can run the phase's `On Failure` event. Before the emulator did this, every scripted gate stayed red, including Tremel's chamber and the class starting rooms.

A gate's direction comes from the map note that the phase names. Walking toward the note puts the player inside the region, and walking back out clears it. A gate blocks entry from outside while its region is not granted. A player already inside can always leave.

## 8. Objects, NPCs and the cursor

**Emulator only** unless marked.

- A new dynamic placeable starts in the state named by `plcdynStartState`. If that field is empty, it starts in `plcdynDisturbedState`. A state the game saved for that placement wins over both. For example, a door whose start state is `Closed` and whose disturbed state is `Open` appears closed.
- When a placeable changes state, its hidden parts are given an explicit part state of 0. On the Trooper's ATV, the hook `On Custom:Default-DestroyedSnap` hides the rear door, which is part 50, in the same change.
- When neither the placeable nor its use ability gives a range, the use range is 1 world unit, which is the range of `abl.player.loot`.
- In the Hutta palace search, using the chess table, the liquor bottle or the wall panel is a 4-second cast each. The third successful search advances the step.
- A treasure chest accepts the loot ability's range as well as its own use distance. In a playtest against the emulator, a Sith Warrior tried to open a security chest from 0.26 units away from its center, which is outside the chest's own use distance of 0.2. The emulator then changed its rule so that the loot ability's range applies. This is the emulator's decision, and it has not been compared with retail.
- NPCs come into view within 9 world units and stay in view out to 13.5 units.
- **Captured:** 68 lifts and moving platforms in the emulator's recordings all work the same way. Each one's spawner row names a `pth.*` path of the area, and it travels that path without stopping, whether or not anyone uses it.
- Each path point holds `holdtime`, the seconds the platform waits there, and `speed`. Korriban's lifts have a speed of 0.1. The Sith Academy lift waits 3 seconds at each end and not at all in between.
- The path record's `pthPathTraversalStyle` is 1 for forward, 2 for backward, 3 for back and forth, 4 for a circuit and 5 for random. Korriban's lifts use 3.
- `plcPathfindingBehavior` is 1 for none, 2 for a door and 3 for a platform. Its id, `4000000710d3bd72`, has not been checked against our `client.gom`.

The cursor action enum (`40000000437f6433`) counts from 1. Its values are Point 1, Attack 2, Talk 3, Interact 4, Open 5, Revive 6, Loot 7, Cast 8, Vendor 9 and Taxi 10. The cursor state enum (`40000000437f6431`) has Valid 1, OutOfRange 2 and Restricted 3. Both ids are **consistent** with our schema.

The client chooses the hover target in script `d000b159420869f4`, function hash `fafceeff`. It scores every node under the mouse and keeps the best one. Every score is at least 0, so any node under the mouse can become the target. Script `d0007c2fe1c5502d`, function hash `f37aad8c`, runs every frame and picks the cursor. The Talk cursor needs the hovered node to have the conversation component `4000000024fb5ab5` and a conversation name. It also needs no earlier choice of Attack, Loot, Vendor or Interact.

### 8.1 Lifts and moving platforms in OpenHero

OpenHero moves every placeable on an open path that is back and forth or a circuit (`placeable_platforms` in `crates/swtor_story/src/placeables.rs`, and `crates/swtor_world/src/platforms.rs`). None of it has been compared with the retail game. These parts are **estimates**:

- The travel time is the distance divided by the speed of the point being left, in a straight line. The speed is read as area units a second, so 0.1 is 1 meter a second. A point without a speed uses 0.1.
- A platform keeps its spawner's turn at the first point, and turns from there as the points do.
- A path whose record gives no style goes back and forth.
- A one-way or random path leaves its object standing still, because what happens at the end is not known.
- A fixed model is solid. The models of a `dyn.` record are solid only where `plcPathfindingBehavior` is 3.

The platforms' clock starts when the area loads, and stops during a conversation. A player who leaves the area partway up comes back to the place they left, not to the platform.

### 8.2 Idle animations, effects and weapons

`npcIdlePackagePrototype` maps 736 package names to an animation action, and
sometimes an effect and a weapon mode. The emulator takes an NPC's package from
the first of these that names one:

1. The spawner row's list. `spnIdleAnimationIndices` gives each row a key into
   `npcListSpawnersIdleAnimationsPrototype`, and one name of that list is
   chosen at random.
2. Property `0x8ea2a60b` of the placed spawner in the room file.
3. `npcIdlePackageSpec` on the NPC record.
4. `npcIdleAnimationClass` on the NPC record, when a package has that name.

The effect loops beside the animation. The emulator clears the idle when the
NPC enters combat.

OpenHero follows the same order (`swtor_world::idles`), but its choice from a
list depends on the spawner's place, so it is the same in every session. The
action table of the body type turns the action into a clip
(`viewer_bodies::placed_idle`). The package's effect script plays with the clip
and stops when the idle ends (`viewer_bodies::idle_effects`). The script's
animations, projectiles, camera shakes, voice and weapon commands are left out.

The weapon mode, 2 or 3, is the client's combat mode (`staCombatMode`: 1 none,
2 melee, 3 ranged, 4 unarmed). The emulator sends it with the weapon drawn while
the NPC rests, and an idle without a mode keeps the weapon put away. OpenHero
does the same while the idle's clip plays. An NPC whose body has no such clip,
or that has no weapon of that kind, keeps its weapon put away.

The order, the clips, the effects and the weapons have not been compared with
the original game.

## 9. Player systems

### 9.1 Tutorials

Client script `d00052947ca1eefc` reports a tutorial as shown or read. Each report carries one tutorial event enum (`4000001ce9d56ab0`), whose values run from 1 to 151. A shown tutorial sets bit `2 × event − 2`, and a read tutorial sets bit `2 × event − 1`. Bits count from 0 inside 64-bit words. The player field `tutStatus` (`4000002eeecbfef0`) holds the list of words, numbered from 1. **Emulator only** for the bit rule. Both ids are in our schema.

| Tutorial | Event | Word | Bit |
| --- | ---: | ---: | ---: |
| Movement, read | 2 | 1 | 3 |
| Quests, read | 3 | 1 | 5 |
| Opening Your Inventory, read | 13 | 1 | 25 |
| Companions, shown | 30 | 1 | 58 |
| Outfitter, read | 122 | 4 | 51 |

### 9.2 Ground quickbar

The ground quickbar has 72 slots, numbered from 1 to 72. Client script `d00061823d67eac4` places an ability by sending a slot number and an ability id. The bar is the container field `conContents` (`400000027e3ed716`) with the container spec `conSpec_quickslot` (`0xe000a35164716466`). Each filled slot is a child node of class `0x4000000436f65393` that holds the ability in `conEntitySpec` (`40000009ae2f555c`). The loadout's full slot list is `chrLoadoutAbilityQuickslotsList` (`400003d260664b0b`). The slot limit is `chrMaxPermittedQuickslotIndex` (`40000040ce7c56b0`). **Emulator only** for the behavior. All field ids are in our schema.

### 9.3 Sprint

`abl.player.sprint` raises movement speed to 1.35 times normal outside combat. Its start effect lasts 2 seconds. While an enemy is engaged, the multiplier drops to 1. Sprint stays switched on through the fight, and the multiplier returns to 1.35 when the fight ends. The multiplier is carried in `effTargetActiveHaste` (`400000057b5c4969`). **Emulator only.** Our record dump did not reach deep enough to show the 1.35 value.

### 9.4 Codex

Codex entries come from Hydra volumes whose `On Enter` group runs `Grant Codex`. A character gets each entry once. The discovery experience uses the entry's own level, not the player's level. **Emulator only.**

| Entry level | Experience | Source |
|---|---|---|
| none | 0 | Emulator only |
| 1, 2, 3, 4 | 90, 220, 355, 505 | Emulator only (its captures of the live game) |
| 5 and up | 150 more per level | Estimate: the last captured step, carried on |

OpenHero keeps what a character has found in `codex.txt` (`swtor_story::codex`). The experience is scaled like any other. An entry's title and text sit in the record's string map under the 64-bit FNV-1a hashes of `NAME` and `TEXT`, and its faction is the hash of `REPUBLIC` or `EMPIRE`. The hash of `TEXT` and both factions match values we had already read from the install. The title's key has not been checked against a codex record; an entry whose title cannot be read shows its record's name.

The Codex window counts, per category, the entries for the character's faction and class. It works these out from the records. The game's own totals (`cdxCategoryTotalsPrototype`) are not read, because it is not known what each level of its tables means. Datacrons are kept as entries, but do not give their permanent bonus yet.

### 9.5 Level sync

`sysAreaInfoTablePrototype` holds one row per area, keyed by the area's internal name. `sysAreaLevelSync` is the highest level a character fights at there, and `sysAreaAreaId` is the area's folder id. Our own census has both fields. A row with no limit, or a limit of 0, leaves the character alone. **Verified** for the fields, **emulator only** for what 0 means.

A character over the limit fights at it. Their base stats, rating curves, base health and standard damage and healing are read at that level. Experience, ability unlocks and loot use the level they earned. **Emulator only.**

Gear is held to the rating of a premium item at the limit (`itmRatings` in `itmRatingTablePrototype`). `itmRatingToItemLevel` turns that rating back into an item level for each quality, which the weapon and armor tables are read at. Endurance, Presence, Mastery, Power, Critical, Defense and Absorption drop with the rating. Accuracy and Alacrity do not. **Emulator only.** The emulator scales these by the ratio of two steps of the rating curve in `cbtStandardRatingInfo`, which is an estimate. Retail gives better gear something more, by an unknown rule.

Flashpoints can also raise a character's level, by mode (`phsStoryModeBolsterLevel` and similar), and each mode can set its own limit (`phsSoloModeLevelSyncStableId` and similar). A limit's id is the 64-bit FNV-1a hash of a name that ends in the level. OpenHero plays every flashpoint in its story mode. It counts the gear of a raised character as premium gear of the raised level, which is **a guess**.

OpenHero's code is `crates/swtor_combat_data/src/level_sync.rs`. `tor areas --levels` lists every area's limit.

### 9.6 Companion gifts

A gift's influence is its quality's points (`itmGiftQualityMap`), times the companion's liking (`itmGiftCategoryInterestMap`), times a factor for the gift's rank less the influence bracket (`itmGiftDeltaRankMap`). The bracket is the highest threshold reached in `chrCompanionAffectionValueToRankMap`. A gift with no `itmGiftAffectionRank` is rank 1. Our own census has the tables. How they combine is **emulator only**.

The giver's stat 258 (`stat_affection_gift`) also raises the gain. OpenHero does not do this yet.

OpenHero's code is `crates/swtor_story/src/gifts.rs`.

### 9.7 Rested experience

A character away from the game builds up one level's cost of rested experience in 8 days, or in 4 days when left in a rest area. While played, it builds up only in a rest area, at the faster rate. It never passes one level's cost, and it doubles what kills give until it runs out. The rates are **emulator only**, though players also report about an eighth of a level a day.

The game's data has no known mark for a rest area: the emulator takes them from its own settings. OpenHero counts player ships, strongholds, the fleets, and any map page named as a cantina. That list is ours.

The emulator stops spending the reserve while an event doubles experience, and gives rested experience to subscribers only. OpenHero does neither.

OpenHero's code is in `crates/sim/src/progression.rs`, `crates/swtor_world/src/rest.rs` and `crates/openhero/src/experience.rs`.

### 9.8 Who can use an item

`cbtWeaponPrototype` gives each weapon kind the ability its user must have (`cbtWpnDataRequiredAbility`, `4000000a2d7b8787`). A combat style has the ones its base package and `apc.pc_default` hand over (`abl.player.proficiency.weapon.*`). Our census has the field. That the emulator checks it this way when stamping outfits, and finds a style's armor the same way, is **emulator only**.

`itmArmorSpec` and `itmShieldSpec` hold the kind's name in upper case as a 64-bit FNV-1a hash. `LIGHT`, `MEDIUM`, `HEAVY` and `ADAPTIVE` match the numbers we had already, so the off-hand kinds were worked out the same way: `SHIELD`, `SHIELD_FORCE`, `FOCUS` and `GENERATOR`.

Items may also ask for a level (`itmMinimumLevel`), a class (`itmRequiredClasses`) or an alignment tier (`itmRequiredAlignmentTier`, -5 to 5, with -100 of unknown meaning). OpenHero reads a positive tier as light, which has not been checked in the game.

OpenHero's rules are in `crates/swtor_combat_data/src/gear_rules.rs`.

### 9.9 Combat styles and loadouts

These facts are emulator only unless noted.

- A character has at most two different combat styles, and both use the Force or both use tech.
- The origin's `chrStoryClassSecondAdvancedClassUnlockQuestId` names the training mission that gives the second style. Its dialogue runs `Unlock Additional Advanced Class`. Player guides say it opens at the end of the class story's third chapter, and then for every character of the legacy. OpenHero does not run that mission yet, so it opens the second style at level 50 instead, which is an estimate.
- A change of style is refused during combat, a conversation or a change of area. A style changed back to has its last discipline and choices. OpenHero does not check for a conversation.
- The emulator keeps loadouts only until the player leaves, and one ground quickbar for each character. SWTOR's loadouts also keep gear, the outfit and the quickbar, by player guides.

OpenHero's rules are in `crates/swtor_story/src/loadout_slots.rs`. What SWTOR does when a loadout's item is gone is not known: OpenHero leaves on what is worn there and tells the player.

### 9.10 Enemy passive abilities

An enemy's packages also hold passive abilities, and the emulator runs some of them: the ones that report to a script, such as a bounty target that marks the players who fight it. These facts are **emulator only** unless noted.

- An enemy's packages are its class package and its own `npcAbilityPackages`, together. Our census has the field on 12,574 NPC records.
- A passive's effect can wait for damage taken, damage dealt, entering or leaving combat, or death, and can check the enemy's health percentage (`IfHealth` with a comparison).
- The action `ExecuteHydraHook` (19) names an event (`effParam` 68), which runs as `On Custom:<event>`. Its `effParam` 69 says whose script runs: 1 the script the effect record names (`effHydra`, `4000000a4fa14a20`, which our census has on 7,692 records), 2 the target's, 3 the scripts of the effects on the target.

OpenHero puts an enemy's passives on when it is first struck or enters combat, and takes them off when the fight ends. That is our choice, so that a crowd standing about costs nothing. Not done:

- What a passive does as the enemy appears, before any fight.
- Owner 3 of `ExecuteHydraHook`.
- A passive that acts on a timer, such as one that damages those around it.
- The levels a package entry covers (`ablAbilityDataRanks`). The emulator leaves out an entry that does not cover the NPC's level.

Which bosses change phase through a passive has not been checked against an install. `tor loadout <npc.…> --sim` prints an enemy's passives.

## 10. Measured retail values

### 10.1 Aggro

The game data names each NPC's aggro package but holds no radius, except where the package name itself contains a distance in metres. The emulator measured these values in retail. **Captured.**

The pull radius is the largest distance at which an NPC engaged the player first, after dropping outliers above twice the median. A fight brought friends when other NPCs engaged the same player within 3 seconds.

| Package | Pull radius | Largest pull | Pulls | Fights | Fights that brought friends | Friends that joined | Farthest friend |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `pkg.aggro.npc.exterior` | 1.304 | 6.832 | 31 | 118 | 68 | 123 | 9.422 |
| `pkg.aggro.npc.exterior_high_baf` | 1.355 | 1.355 | 5 | 10 | 7 | 13 | 8.157 |
| `pkg.aggro.npc.exterior_no_baf` | 5.119 | 6.818 | 19 | 66 | 33 | 55 | 4.399 |
| `pkg.aggro.npc.interior` | 0.497 | 0.982 | 18 | 75 | 33 | 59 | 2.249 |
| `pkg.aggro.npc.interior_no_baf` | 0.888 | 0.888 | 8 | 34 | 16 | 28 | 1.851 |
| `pkg.aggro.npc.standard` | 1.571 | 2.658 | 26 | 113 | 73 | 132 | 2.944 |

All distances are in world units. The samples are small. The `exterior_no_baf` package pulls from farther away than `exterior`, which is unexpected. OpenHero therefore gives `exterior_no_baf` the `exterior` radius of 13.04 m. That replacement is an inference. "Farthest friend" is the farthest NPC that joined, not a call radius, and it counts members of the same encounter. OpenHero therefore gives no package a friend radius, and pulls only the linked encounter. These values should be treated as rough guides.

### 10.2 Loot and NPC health

The emulator also measured retail corpse loot for 21 NPC loot packages, the contents of 9 treasure chests and 4 lootboxes, and NPC health and avoidance for a set of templates and levels. Each loot entry records how many kills dropped a box, how often credits appeared and in what range, and which items appeared and how often. A health example is template `0xe0000595dae0b373`, which had 40 health at level 2 across 129 observations. These tables are kept outside the repository for reference. They feed `LOOT-TABLES-RECONSTRUCTION-DESIGN.md` and `NPC-STATS-RECONSTRUCTION-DESIGN.md`.

## 11. Field ids from gom.js need checking

The emulator takes its field names from `gom.js`, the SWTOR-Slicers name table. `gom.js` stores ids as JavaScript numbers, which cannot hold every 64-bit id exactly. 735 of its 11,911 ids are exact multiples of 10,000 in decimal, and most of those are probably rounded. For example, `gom.js` gives `hydConditionWeight` as `4611686042048570000`, but the real id in our install is `400000057feea290`, which is `4611686042047521424`. Any id taken from `gom.js` that ends in `0000` in decimal must be checked against `client.gom` before use.

## 12. Gaps

1. The id of `hydCompiledConditionList` is not confirmed. It is not in our schema, and we did not see it in a record dump.
2. The deeper Hydra fields, which are the commands, values, actors, condition terms, delay offsets and compiled conditions, have not been seen in a record dump. `tor gom --show` stops at about the third level of nesting.
3. The members of `hydTriggerBlock` have no known meaning.
4. The Hydra behavior in sections 4.2, 4.4 and 4.5 is the emulator's model. Nobody has compared it with retail for OpenHero.
5. The sprint multiplier of 1.35 has not been seen in our data.
6. The script `0xd000ff835ab130eb` is listed in `scriptdef.list` but has no file.
7. Two other files in `systemgenerated/` are not read by the SCPT loader and are not decoded. They are `f4f18e703641cf01`, 7.9 MB, and `e4b96113c75a71e6`, 414 KB.
8. The names of the server methods and the node reply message are unknown.
9. Line actions other than boolean assignments are unknown.
10. The emulator does not model group-owned phases.
11. Warzone, heartbeat, perception and scanner events have no known trigger.
12. The measured retail tables are small.
