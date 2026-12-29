---
schema_version: 1
id: npc-hostility-and-faction-combat-plan
title: Quest-area NPC hostility and faction combat implementation plan
created: 2026-12-22
status: pending
depends_on:
  - phased-npcs-and-world-items-plan#PNP-3
  - phased-npcs-and-world-items-plan#PNP-5
extends:
  - phased-npcs-and-world-items-plan
  - hydra-parity-spec
rollout_order:
  - NFC-1
  - NFC-2
  - NFC-3
  - NFC-4
  - NFC-5
  - NFC-6
  - NFC-7
  - NFC-8
---

# Quest-area NPC hostility and faction combat implementation plan

> **Status on 29 December 2026: all eight packages have code.** The `status: pending` lines below were never updated. Section 2.2 and section 3.3 describe the state on 22 December 2026, before the work.
>
> - **NFC-1:** `crates/sim/src/factions.rs`.
> - **NFC-2 and NFC-4:** `crates/viewer_combat/src/armory.rs`.
> - **NFC-3:** `crates/viewer_combat/src/script_requests.rs`, not `combat_input.rs`.
> - **NFC-5:** `crates/sim/src/ai.rs`.
> - **NFC-6 and NFC-7:** `crates/viewer_combat/src/combat_input.rs`.
> - **NFC-8:** `tor faction-trace`.

This document diagnoses why quest-area NPCs appear non-hostile in OpenHero and specifies the clean-room architecture for retail-accurate faction hostility, dynamic faction promotion, and NPC-versus-NPC combat. It pairs directly with `docs/PHASED-NPCS-AND-WORLD-ITEMS-IMPLEMENTATION-PLAN.md` so visibility phasing, Hydra faction changes, and combat unit arming operate under one coherent lifecycle.

---

## 1. Scope and relationship to existing documents

OpenHero currently separates world NPCs into non-combat `AreaNpc` entities and hostile `sim::Unit` combatants using a one-time static check at spawn time. That split breaks quest NPCs that turn hostile mid-mission, drops nearby duplicate enemies during streaming, and prevents opposing NPC factions from fighting one another in ambient skirmishes.

- **`docs/PHASED-NPCS-AND-WORLD-ITEMS-IMPLEMENTATION-PLAN.md`**: That plan governs whether an NPC or encounter is visible and active through `PhaseState` and `sync_phase_visibility`. This plan governs how an active NPC is armed into `sim::World`, how its faction determines hostility toward the player and other NPCs, and how Hydra `Set Faction` promotes or demotes an `AreaNpc` without breaking phasing.
- **`docs/HYDRA-PARITY-SPEC.md`**: Staged world battles rely on Hydra `On Enter Idle`, `Set Callback Timer`, `On Timer Callback`, `Set Target`, `Use Ability`, `Execute Ability`, `Set Faction`, `On Enter Combat`, `On Encounter Aggro`, and `On Survive Combat`. This plan wires those hooks to non-player combatants as well as hostile mobs.
- **`docs/SIMULATED-POPULATION-DESIGN.md`**: Simulated hub population already uses `sim::pop::clamp_non_lethal_hp` and `Brain::non_lethal_floor_pct` for Fleet skirmishes. This plan generalizes non-lethal combat floors and faction opposition to real area NPCs driven by `chrFactionPackagesPrototype` data.

---

## 2. Why quest-area NPCs are non-hostile

### 2.1 Live archive trace of the Tython Gnarls cave

Tracing `qst.location.tython.class.jedi_knight.attack_of_the_flesh_raiders` (`e000d8e514c906c4`, "Attack of the Flesh Raiders") in `tython_blockout` (area `4611686019869492753`) exposes four distinct enemy groups inside the Gnarls cave:

1. **Step 8 Task 1 ("Defeat Flesh Raider Predators")**: Tracks `enc.location.tython.class.jedi_knight.attack_of_the_flesh_raiders.callef_flesh_raiders` (`e00019ac2de38ca4`), which places five spawners at coordinates `(422..436, -73..-72, -855..-841)` in metres. Slot `"A"` resolves to `spn...flesh_raider_predator` (`e00057e40167c5ed`) and `npc...flesh_raider_predator` (`e000d851fb6e0fa7`). That NPC carries `npcFaction` (`0x4000_0009_7e10_ebab`) equal to `2335203698424887668` (`hostile1`, Republic and Empire attitude `Enum(2)` Hostile), `npcAggressive` (`0x4000_0008_2cfb_e217`) equal to `Bool(true)`, `npcAggroPackage` (`0x4000_0007_f6b3_b43d`) equal to `"pkg.aggro.npc.exterior"`, Level 1, 30 HP, and ability bar `[Melee]`. Two of the five spawners sit at `(435.7, -73.7, -841.4)` and `(436.6, -73.7, -842.5)`, which are only `1.42 m` apart.
2. **Step 8 Task 2 ("Defeat Callef")**: Tracks `npc.location.tython.class.jedi_knight.attack_of_the_flesh_raiders.callef` (`e00037c7d129f7da`) via encounter `enc...callef` (`e000fbc653f7e9ea`) at `(438.9, -73.7, -840.6)`. Callef carries `npcFaction` equal to `-878620586690540766` (`republic_utility_npc`, Republic and Empire attitude `Enum(3)` Friendly), Level 2, 270 HP, and ability bar `[Hilt Strike, Lunge]`. He starts friendly for his conversation and turns hostile only when the conversation advances to Step 8 Task 2.
3. **Cavern trash (`gnarls_instance_flesh_raiders`)**: Encounter `enc.location.tython.class.jedi_knight.attack_of_the_flesh_raiders.gnarls_instance_flesh_raiders` (`e000c40d736aa228`) places 13 spawners across `(280..427, -83..-54, -821..-769)`. Slot `"A"` spawns seven `flesh_raider_brutalisk` (`e000d7fbd93d4807`) units and Slot `"B"` spawns six `flesh_raider_ravager` (`e0000c89c70596ae`) units. Both carry `npcFaction = 2335203698424887668` (`hostile1`), `npcAggressive = None` (unset), `npcAggroPackage = "pkg.aggro.npc.interior"`, Level 3, 100 HP, and ability bar `[Melee]`.
4. **Cinematic Flesh Raiders**: `flesh_raider_predator_cinematic_1` (`e000d09dd4deb9f6`) and `flesh_raider_predator_cinematic_2` (`e000d19dd4debf43`) carry `npcFaction = 3780939478746129694` (`friendly`, attitude `Enum(3)` Friendly) so they do not attack during intro cinematics unless scripted.

### 2.2 Seven engine root causes in OpenHero

The current arming pipeline runs `swtor_world::spawners::area_spawners_from` through `viewer_area::area_stream` (`immediate_spawners` or `PendingAreaNpcs` drained by `stream_area_npcs` within `DEFAULT_NPC_STREAM_RADIUS = 65.0 m`), queues entries into `PendingAreaEnemies.queue`, and builds combatants in `viewer_combat::armory::arm_area_enemies` via `build_area_enemy_spec`. Seven specific defects cause quest-area NPCs to remain non-hostile or inert:

1. **Static faction gate and incomplete `mission_foe` matching (`crates/viewer_combat/src/armory.rs:4015-4045`)**: `build_area_enemy_spec` returns `None` unless `armory.factions.is_hostile_to(faction_id, empire_player)` is `true` or `mission_target` (`forced || mission_foe(...)`) is `true`. `mission_foe` only checks `missions.kills(&spawner.fqn)` and `missions.kills(&encounter.fqn)`. Friendly-faction quest bosses such as Callef whose kill task names an `npc.*` FQN fail `mission_foe` and sit in `PendingAreaEnemies::dormant` until `wake_mission_targets` (`armory.rs:3976-4012`) matches `missions.current_kill_target`.
2. **`WorldCommand::SetFaction` cannot promote an `AreaNpc` to a combatant (`crates/viewer_combat/src/combat_input.rs:6058-6070`)**: Hydra `Set Faction` searches only existing `sim::Unit` entries in `game.world.units` and flips `u.hostile`. Any NPC skipped by `arm_area_enemies` has no `sim::Unit`, no `Brain::swtor`, and no `Body(id)`, so `Set Faction` silently drops the command. It also parses only substring guesses (`"hostile"`, `"enemy"`, `"aggro"`, `"friendly"`, `"neutral"`) instead of resolving real `cbtFactionString` names from `FactionTable`, and it never updates `game.npc_attitudes`.
3. **Stale `npc_attitudes` on quest-flipped NPCs (`crates/viewer_combat/src/armory.rs:3729-3731, 4096-4126`)**: `arm_area_enemies` writes `game.npc_attitudes` from static `record_attitude` (`FactionTable::is_hostile_to`) even when `forced` is `true`. Nameplates, target rings (`target_ring.rs:722`), and hover glow (`hover_glow.rs:233`) read `game.npc_attitudes`, so a quest-flipped enemy still displays friendly green UI cues.
4. **Look deduplication drops combat spawners (`crates/viewer_area/src/area_stream.rs:5021, 6351` and `crates/viewer_bodies/src/lib.rs:2747-2759`)**: When two spawners share the same appearance within `1.5 m`, `dress_area_npc` returns `DressAreaOutcome::Deduplicated` and skips pushing the second spawner into `PendingAreaEnemies`. In `callef_flesh_raiders`, two Flesh Raider Predators stand `1.42 m` apart, so one predator is silently dropped from combat.
5. **Encounter `max_alive` cap leaves excess spawned NPCs unarmed (`crates/viewer_combat/src/armory.rs:3920-3936`)**: When an encounter reaches `spnEncounterMaxAlive` (`0x4000_0004_382d_9b19`), `arm_area_enemies` executes `continue` without hiding or despawning the already-spawned `AreaNpc` visual entity. Those extra models stand in the world as inert, non-hostile statues.
6. **Empty ability bar drops NPCs from combat (`crates/viewer_combat/src/armory.rs:4054-4056`)**: When `npc_fight_scaled` returns an empty `fight.kit.bar` (for example, an NPC missing `npcClassPackage` or `npcAbilityPackages`), `build_area_enemy_spec` returns `None`. The NPC remains an unarmed `AreaNpc` instead of receiving a fallback basic melee or blaster kit.
7. **Streaming cadence and world-event suppression**: Gnarls cave spawners sit more than 1 km from `gnarls_spawn`, so they enter `deferred_spawners` and stream at `MAX_PER_FRAME = 1` within `65.0 m` (`area_stream.rs:6100`). Dynamic event enemies such as `*.dynamic_events.tython.flesh_raider_assault.*` stay suppressed unless `OPENHERO_EVENTS` includes them.

---

## 3. Retail-accurate NPC-versus-NPC combat data model and gaps

### 3.1 Observable faction matrix in `chrFactionPackagesPrototype`

Record `chrFactionPackagesPrototype` (`e000e0cb7de8de3a`) defines every faction package inside `chrFactionSpecToPackageMap`. Each package contains five fields relevant to combat:

| GOM field ID | Field name | Type | Observable role |
| :--- | :--- | :--- | :--- |
| `CBT_FACTION_STRING` | `cbtFactionString` | string | Symbolic faction name (such as `republic`, `empire`, `hostile1`, `hostile2`, `republic_staged`, `hostile1_realdamage`, `wildlife_predator`, `wildlife_prey`, `scripted_hostile_nokill`). |
| `CHR_FACTION_REPUBLIC_ATTITUDE` | `chrFactionRepublicAttitude` | enum | Attitude toward Republic players (`Hostile`, `Neutral`, `Friendly`). |
| `CHR_FACTION_EMPIRE_ATTITUDE` | `chrFactionEmpireAttitude` | enum | Attitude toward Empire players (`Hostile`, `Neutral`, `Friendly`). |
| `0x4000_000b_93ae_bf77` | `chrFactionPackageOpposingFactions` | map (`i64 -> bool`) | Set of opposing faction package IDs that this faction attacks on sight. For example, `republic` (`1086966210362573345`) opposes Imperial factions, `republic_help` opposes `hostile1` (`2335203698424887668`) and `hostile2`, and `hostile1` opposes `republic`, `republic_help`, `empire`, and `empire_help`. |
| `0x4000_0009_6d06_6cda` | `chrFactionPackageDefendedFactions` | map (`i64 -> bool`) | Set of allied faction package IDs that this faction assists when those allies take damage or pull aggro nearby. |
| `4611686059549131191` (`0x4000_0009_930c_01b7`) | `chrFactionPackageDealRealDamageToNpcs` | bool | Distinguishes lethal NPC-versus-NPC combat (`true` on `republic`, `empire`, `hostile1_realdamage`, `hostile2_realdamage`, `defend_players_real_damage`, `wildlife_predator`, `wildlife_prey`) from non-lethal staged skirmishes (absent or `false` on `republic_staged`, `empire_staged`, `hostile1`, `hostile2`, `scripted_hostile_nokill`). |

### 3.2 Live skirmish examples in SWTOR archives

- **Tython Gnarls staged battles**: Encounters `enc.location.tython.mob.poi02.e01_gnarls_staged01` through `e01_gnarls_staged04` pair `gnarls_guard` (`npcFaction = 1086966210362573345` `republic`, `pkg.aggro.small`) against `flesh_raider_hunter` (`hostile1`). Spawners in `staged02` attach `hyd.location.tython.staged.gnarls_staged.staged02.inst_combat_pistol_staged02` (`e0007a9a3d493294`), which handles `On Enter Idle` by scheduling `Set Callback Timer` and executing `On Timer Callback` to fire abilities at `gnarls_guard` and `plc.location.universal.training_dummy_invis_target`.
- **Ord Mantell skirmishes (`ord_resize`, area `4611686019802843831`)**: `enc.location.ord_mantell.class.trooper.mannett_point.enc_battlers` pits `mannett_point_battler` against `mannett_point_enforcer_droid`, and `e03_drelliad_village_staged_01` through `02` stage `staged_mantellian_defender` and `staged_drelliad_defender` against separatist attackers.

### 3.3 Exhaustive list of current NPC-versus-NPC combat gaps

1. **Incomplete `FactionTable` (`crates/fmt_swtor/src/gom/known.rs:4199-4259`)**: Parses only `cbtFactionString`, `CHR_FACTION_REPUBLIC_ATTITUDE`, and `CHR_FACTION_EMPIRE_ATTITUDE`. It omits `chrFactionPackageOpposingFactions`, `chrFactionPackageDefendedFactions`, and `chrFactionPackageDealRealDamageToNpcs`.
2. **Binary `hostile: bool` and coarse `Alignment` (`crates/sim/src/lib.rs:851, 1132` and `crates/sim/src/pop.rs:14-35`)**: `sim::Unit` has no `faction_id: Option<i64>` and no faction matrix lookup. `Alignment::Mob.opposes(Alignment::Mob)` returns `false`, so two opposing non-player factions (such as `hostile1` versus `hostile2`, or `wildlife_predator` versus `wildlife_prey`) can never fight.
3. **Friendly and defender area NPCs never enter `sim::World` (`crates/viewer_combat/src/armory.rs:4031-4045`)**: `build_area_enemy_spec` skips every NPC not hostile to the player, so `gnarls_guard`, `temple_padawan_male`, `kalikori_bodyguard`, and `mannett_point_battler` never receive a `sim::Unit` or `Brain::swtor`.
4. **Non-lethal combat floor is disconnected from area NPCs (`crates/sim/src/lib.rs:2441-2455`)**: `sim::pop::clamp_non_lethal_hp` and `Brain::non_lethal_floor_pct` are wired only to Fleet `SimPopNpc` units in `viewer_area/src/pop.rs`. In addition, `sim/src/lib.rs:2442` checks `non_lethal_floor_pct` only on the attacker's brain rather than checking both attacker `deal_real_damage_to_npcs` and target staged/unkillable status.
5. **No Hydra staged combat loop for non-hostile units (`crates/viewer_combat/src/combat_input.rs:5257`)**: `On Enter Combat` fires only for `u.hostile` units, and `Set Target` / `Use Ability` / `Execute Ability` cannot target or be run by friendly defender NPCs that lack a `sim::Unit`.
6. **Incomplete player intervention, tagging, and credit rules**:
   - `engaged_by_player` (`crates/sim/src/lib.rs:2447`) flips to `true` only on direct `Alignment::Player` damage hits. It does not trigger on player taunts, periodic damage-over-time ticks, companion hits, or player heals on a friendly defender fighting that mob.
   - `missions.record_kill` (`crates/viewer_combat/src/combat_input.rs:1663`) lacks a tagging guard to prevent free kill credit or loot when an NPC kills another NPC without player participation.
   - `Brain::swtor` (`crates/sim/src/ai.rs:585-650`) does not check `DefendedFactions` to assist nearby attacked allies and does not run `On Perceive` checks for NPC-versus-NPC target acquisition.

---

## 4. Target architecture for hostility and faction combat

### 4.1 Full `FactionTable` and `sim::FactionMatrix`

1. **Extend `FactionPackage` (`crates/fmt_swtor/src/gom/known.rs`)**: Parse `opposing_factions: HashSet<i64>` (`0x4000_000b_93ae_bf77`), `defended_factions: HashSet<i64>` (`0x4000_0009_6d06_6cda`), and `deal_real_damage_to_npcs: bool` (`4611686059549131191`). Add `FactionTable::by_name(&self, token: &str) -> Option<&FactionPackage>` for case-insensitive `cbtFactionString` lookups.
2. **Add deterministic `FactionMatrix` to `sim` (`crates/sim/src/factions.rs`)**: Store compact per-faction opposition sets, defended sets, real-damage flags, and player attitudes inside `sim::World`. Add `faction_id: Option<i64>` to `sim::Unit`.
3. **Replace binary opposition checks**: Add `World::opposes(&self, a: &Unit, b: &Unit) -> bool` and `World::defends(&self, helper: &Unit, ally: &Unit) -> bool`:
   - `Alignment::Crowd` never opposes or is opposed by any unit.
   - If either unit is the player or a player-owned companion (`master == Some(PLAYER)`), evaluate the NPC's `faction_id` attitude toward the player's faction (Republic or Empire), falling back to `u.hostile` when `faction_id` is `None`.
   - If both units are NPCs with `faction_id`, return `true` when `a.faction_id` lists `b.faction_id` in `opposing_factions` (or symmetrically if `b` opposes `a` and `a` is already threatened by `b`).
   - Keep `Alignment::opposes` as a fallback only for synthetic `SimPopNpc` units that carry no `faction_id`.

### 4.2 Arming rules, dynamic promotion, and deduplication fixes

1. **Broaden `build_area_enemy_spec` (`crates/viewer_combat/src/armory.rs`)**:
   - Arm an NPC into `sim::World` whenever any of these four conditions holds:
     1. Its faction is hostile to the player.
     2. It is a mission kill target (`mission_foe`, matching `spawner.fqn`, `encounter.fqn`, or `npc.fqn`).
     3. Its faction has a non-empty `opposing_factions` or `defended_factions` set and another opposing spawner exists within `45 m` in the area (for example, `gnarls_guard`, `mannett_point_battler`, or wildlife packs).
     4. Its spawner or encounter attaches a Hydra script that executes `Set Target`, `Use Ability`, `Execute Ability`, or `Set Faction`.
   - Friendly non-combatants (vendors, static quest givers, ambient citizens with no opposing factions nearby and no combat Hydra script) remain lightweight `AreaNpc` entities without `sim::Unit` overhead.
   - If `fight.kit.bar.is_empty()` for a forced or combat-eligible NPC, synthesize a fallback basic strike ability (`Melee` or `Blaster Shot` based on weapon slot) instead of returning `None`.
2. **Fix look deduplication for combat spawners (`crates/viewer_area/src/area_stream.rs` and `crates/viewer_bodies/src/lib.rs`)**:
   - Never deduplicate spawners that belong to an encounter (`spawner.encounter.is_some()`) or that carry a hostile faction or mission kill target. Look deduplication applies only to identical ambient non-combat props and static background NPCs.
3. **Fix `spnEncounterMaxAlive` excess spawns (`crates/viewer_combat/src/armory.rs`)**:
   - When `spnEncounterMaxAlive` is reached, park the excess entity immediately in `PhaseState` (hidden `Visibility::Hidden`, excluded from hover, interaction, and patrols) or defer spawning until a living slot dies, rather than leaving an unarmed visible statue in the world.
4. **Promote `AreaNpc` dynamically on `WorldCommand::SetFaction` and `wake_mission_targets`**:
   - Resolve `WorldCommand::SetFaction { target, faction }` against `FactionTable::by_name` first (falling back to substring hostility only when no package matches).
   - If the target already has a `sim::Unit` (in `game.world.units` or `game.phased_units`), update `u.faction_id`, `u.hostile`, and `game.npc_attitudes` immediately.
   - If the target is currently an unarmed `AreaNpc` (for example, Callef or a cinematic Flesh Raider turned hostile by Hydra), enqueue it into `PendingAreaEnemies` with `forced = true` and `faction_override = Some(new_faction_id)` so `arm_area_enemies` promotes it to a full `sim::Unit` + `Brain::swtor` + `Body(id)` on the same frame.
   - Whenever `arm_area_enemies` arms a `forced` or `faction_override` unit, write `game.npc_attitudes` from the **effective** `faction_id` and `hostile` flag, not the static prototype record, so nameplates, target rings, and hover glow turn red immediately.

### 4.3 Non-lethal staged skirmishes, ally assist, and player intervention

1. **Dual-sided non-lethal HP floor (`crates/sim/src/lib.rs`)**:
   - Replace the attacker-only floor check with a helper `is_non_lethal_npc_hit(&world, attacker, target) -> bool`.
   - When both `attacker` and `target` are non-player NPCs and `!target.engaged_by_player`:
     - If `!attacker_faction.deal_real_damage_to_npcs` OR `target_faction.name` ends with `_staged` / `_nokill` OR `target.brain.non_lethal_floor_pct.unwrap_or(0) > 0`, clamp target HP to `max(1, target.max_hp * floor_pct / 100)` (default `35%` for staged factions).
   - Once `target.engaged_by_player` becomes `true`, the non-lethal floor lifts so the player can kill the target normally.
2. **Staged combat Hydra hooks (`crates/viewer_combat/src/combat_input.rs`)**:
   - Fire `On Spawn`, `On Enter Idle`, `On Enter Combat`, `On Survive Combat`, and `On Death` for **all** armed `sim::Unit` combatants (friendly defenders and hostile mobs alike), not only `u.hostile` units.
   - Support Hydra `Set Target` and `Use Ability` / `Execute Ability` targeting both NPCs and dummy placeables (`plc.location.universal.training_dummy_invis_target`) by resolving target coordinates and playing ability animations/VFX even against non-unit dummy anchors.
3. **`DefendedFactions` ally assist and `On Perceive` (`crates/sim/src/ai.rs`)**:
   - When a unit takes damage from an enemy, nearby idle allies whose `defended_factions` contains the victim's `faction_id` add threat against the attacker and enter combat.
   - In `Brain::swtor`, allow idle combatants to acquire opposing-faction NPCs within their `npcAggroPackage` radius (respecting `npcAggressive` for proactive pulls and `Set Target` for scripted loops), while capping NPC-versus-NPC aggro range to `18 m` so distant zones do not chain-pull across rooms.
4. **Player intervention, tagging, kill credit, and loot (`crates/sim/src/lib.rs` and `crates/viewer_combat/src/combat_input.rs`)**:
   - Set `target.engaged_by_player = true` whenever the player or the player's summoned companion deals direct damage, deals periodic damage, applies a taunt or debuff, or heals a friendly NPC currently in combat with `target`.
   - Gate `missions.record_kill` and loot-corpse generation on `unit.engaged_by_player == true`. If a real-damage NPC kills another NPC without player participation, the corpse despawns cleanly without granting unearned quest credit or loot.
   - When a player attacks a staged enemy and then disengages or leashes, `On Survive Combat` followed by `On Enter Idle` resets `engaged_by_player = false` and resumes the ambient skirmish loop.

### 4.4 Integration with `PHASED-NPCS-AND-WORLD-ITEMS-IMPLEMENTATION-PLAN.md`

Phasing and hostility compose cleanly without competing mutations:

1. **Visibility before combat**: `arm_area_enemies` evaluates `swtor_story::phases::resolve_visibility` before inserting a newly armed `sim::Unit`. If hidden, the unit is inserted directly into `Game::phased_units` with `Visibility::Hidden` and `FoeWalk::active = false`. A phased-out combatant never enters `game.world.units`, never pulls opposing NPCs, never runs `On Enter Idle` staged timers, and never participates in `DefendedFactions` assists.
2. **Faction changes on parked units**: When Hydra executes `Set Faction` on a unit currently parked in `Game::phased_units`, the faction override is stored on the parked unit and in `PhaseState` so that when `Set Active(true)` or a quest step unparks it, it enters `game.world.units` with its updated faction and `npc_attitudes`.
3. **Quest-step activation of friendly-turned-hostile bosses (Callef pattern)**: When a conversation closes and advances the quest to a step that flips an NPC hostile (`wake_mission_targets` or Hydra `Set Faction`), `PhaseState` verifies the NPC is visible, `arm_area_enemies` promotes the `AreaNpc` to a `sim::Unit`, `npc_attitudes` updates to `Hostile`, and threat is added on `PLAYER` if within `ENGAGE_ON_SHOW_CM` (`4000` cm).

---

## 5. Ordered implementation work packages

### NFC-1 Extend `FactionTable` and add `sim::FactionMatrix`

```yaml
id: NFC-1
title: Extend FactionTable and add sim::FactionMatrix
status: pending
depends_on: []
files:
  - crates/fmt_swtor/src/gom/known.rs
  - crates/sim/src/factions.rs
  - crates/sim/src/lib.rs
symbols:
  - FactionPackage
  - FactionTable::by_name
  - FactionMatrix
  - Unit::faction_id
  - World::opposes
  - World::defends
data_files: []
verification:
  - cargo test -p fmt_swtor faction
  - cargo test -p sim factions
```

1. Parse `chrFactionPackageOpposingFactions` (`0x4000_000b_93ae_bf77`), `chrFactionPackageDefendedFactions` (`0x4000_0009_6d06_6cda`), and `chrFactionPackageDealRealDamageToNpcs` (`4611686059549131191`) in `FactionTable::from_fields` (`crates/fmt_swtor/src/gom/known.rs`), and add `FactionTable::by_name`.
2. Add `crates/sim/src/factions.rs` defining `FactionMatrix`, attach it to `sim::World`, add `faction_id: Option<i64>` to `sim::Unit`, and implement `World::opposes` and `World::defends`.

### NFC-2 Fix `mission_foe`, look deduplication, `max_alive` excess spawns, and empty bars

```yaml
id: NFC-2
title: Fix mission_foe, look deduplication, max_alive excess spawns, and empty bars
status: pending
depends_on:
  - NFC-1
  - PNP-5
files:
  - crates/viewer_combat/src/armory.rs
  - crates/viewer_area/src/area_stream.rs
  - crates/viewer_bodies/src/lib.rs
symbols:
  - mission_foe
  - build_area_enemy_spec
  - arm_area_enemies
  - dress_area_npc_cached
  - dress_area_npc_prepared
data_files: []
verification:
  - cargo test -p viewer_combat armory
```

1. Extend `mission_foe` to match `missions.kills(&npc_fqn)` in addition to `spawner.fqn` and `encounter.fqn`.
2. Disable `1.5 m` look deduplication in both `dress_area_npc_cached` and `dress_area_npc_prepared` (`crates/viewer_bodies/src/lib.rs`) as well as their call sites in `crates/viewer_area/src/area_stream.rs` for any spawner belonging to an encounter, hostile faction, or mission kill target.
3. Park or hide excess `spnEncounterMaxAlive` entities in `arm_area_enemies` instead of leaving unarmed visible `AreaNpc` entities in the world.
4. Provide a fallback basic strike ability when `npc_fight_scaled` yields an empty `fight.kit.bar` for a combat-eligible NPC.

### NFC-3 Dynamic `AreaNpc` promotion and accurate `npc_attitudes` on `Set Faction`

```yaml
id: NFC-3
title: Dynamic AreaNpc promotion and accurate npc_attitudes on Set Faction
status: pending
depends_on:
  - NFC-1
  - NFC-2
  - PNP-3
files:
  - crates/viewer_combat/src/combat_input.rs
  - crates/viewer_combat/src/armory.rs
  - crates/openhero_state/src/lib.rs
symbols:
  - WorldCommand::SetFaction
  - PendingAreaEnemies
  - wake_mission_targets
data_files: []
verification:
  - cargo test -p viewer_combat combat_input
```

1. Resolve `WorldCommand::SetFaction` through `FactionTable::by_name`, updating `u.faction_id`, `u.hostile`, and `game.npc_attitudes` on living or parked units.
2. When `Set Faction` targets an unarmed `AreaNpc`, enqueue it into `PendingAreaEnemies` with `forced = true` and `faction_override = Some(faction_id)` so it promotes into a full `sim::Unit` on the same frame.
3. Update `arm_area_enemies` to compute `game.npc_attitudes` from the unit's effective `faction_id` and `hostile` state rather than static `record_attitude`.

### NFC-4 Arm friendly, defender, and staged skirmish area NPCs

```yaml
id: NFC-4
title: Arm friendly, defender, and staged skirmish area NPCs
status: pending
depends_on:
  - NFC-1
  - NFC-2
files:
  - crates/viewer_combat/src/armory.rs
  - crates/viewer_area/src/area_stream.rs
symbols:
  - build_area_enemy_spec
  - arm_area_enemies
data_files: []
verification:
  - cargo test -p viewer_combat armory
```

1. In `build_area_enemy_spec`, arm friendly and neutral area NPCs whose faction has opposing or defended factions with an opposing spawner within `45 m`, or whose Hydra script uses combat commands (`Set Target`, `Use Ability`, `Execute Ability`, `Set Faction`).
2. Populate `sim::Unit::faction_id`, `Alignment`, and `Brain::non_lethal_floor_pct` (`Option<u8>`) from `FactionPackage` (`Some(35)` when `!deal_real_damage_to_npcs` or `*_staged` / `*_nokill`, `None` otherwise).

### NFC-5 Dual-sided non-lethal HP floors and `DefendedFactions` AI assist

```yaml
id: NFC-5
title: Dual-sided non-lethal HP floors and DefendedFactions AI assist
status: pending
depends_on:
  - NFC-1
  - NFC-4
files:
  - crates/sim/src/lib.rs
  - crates/sim/src/ai.rs
  - crates/sim/src/pop.rs
symbols:
  - is_non_lethal_npc_hit
  - clamp_non_lethal_hp
  - Brain::swtor
data_files: []
verification:
  - cargo test -p sim ai
  - cargo test -p sim pop
```

1. Update damage resolution in `crates/sim/src/lib.rs` to check `is_non_lethal_npc_hit` against both attacker `deal_real_damage_to_npcs` and target staged/floor rules whenever `!target.engaged_by_player`.
2. Update `Brain::swtor` in `crates/sim/src/ai.rs` to acquire opposing-faction targets via `World::opposes` (within `npcAggroPackage` radius capped at `18 m` for NPC-versus-NPC pulls) and assist nearby attacked allies via `World::defends`.

### NFC-6 Staged Hydra combat hooks for all armed combatants

```yaml
id: NFC-6
title: Staged Hydra combat hooks for all armed combatants
status: pending
depends_on:
  - NFC-4
  - NFC-5
files:
  - crates/viewer_combat/src/combat_input.rs
  - crates/viewer_area/src/hydra/commands.rs
symbols:
  - dispatch_command
data_files: []
verification:
  - cargo test -p viewer_combat combat_input
  - cargo test -p viewer_area hydra
```

1. Fire `On Spawn`, `On Enter Idle`, `On Enter Combat`, `On Survive Combat`, and `On Death` for all living `sim::Unit` entities regardless of `u.hostile`.
2. Support Hydra `Set Target`, `Use Ability`, and `Execute Ability` for non-hostile armed combatants targeting opposing NPCs or invisible training-dummy placeables (`plc.location.universal.training_dummy_invis_target`).

### NFC-7 Player intervention, tagging, kill credit, and loot rules

```yaml
id: NFC-7
title: Player intervention, tagging, kill credit, and loot rules
status: pending
depends_on:
  - NFC-5
  - NFC-6
files:
  - crates/sim/src/lib.rs
  - crates/viewer_combat/src/combat_input.rs
symbols:
  - Unit::engaged_by_player
  - Missions::record_kill
data_files: []
verification:
  - cargo test -p sim combat
  - cargo test -p viewer_combat combat_input
```

1. Set `target.engaged_by_player = true` on direct player or companion damage, periodic damage ticks, taunts, debuffs, and player heals on a friendly NPC currently fighting `target`.
2. Reset `engaged_by_player = false` when a mob leashes back to home and fires `On Survive Combat`.
3. Gate `missions.record_kill` and loot generation in `combat_input.rs` on `unit.engaged_by_player == true`.

### NFC-8 Live-archive CLI trace harness for hostility and faction combat

```yaml
id: NFC-8
title: Live-archive CLI trace harness for hostility and faction combat
status: pending
depends_on:
  - NFC-3
  - NFC-5
  - NFC-7
files:
  - crates/cli/src/faction_trace.rs
  - crates/cli/src/main.rs
symbols:
  - faction_trace::run
data_files: []
verification:
  - systemd-run --user --scope -p MemoryMax=4G cargo run -p cli -- faction-trace --all
```

1. Add `tor faction-trace` in `crates/cli/src/faction_trace.rs` that loads real `.tor` archives through the compiled `fmt_swtor`, `swtor_world`, `swtor_story`, and `sim` pipeline and verifies all three live traces in Section 6.2.

---

## 6. Verification plan

### 6.1 Unit and integration tests

- **`fmt_swtor` faction tests**: Verify `FactionTable::from_fields` decodes `opposing_factions`, `defended_factions`, and `deal_real_damage_to_npcs`, and verify `by_name` lookup.
- **`sim` faction and combat tests**:
  - Verify `hostile1` opposes `republic` and `empire`, `wildlife_predator` opposes `wildlife_prey`, and `Crowd` opposes nobody.
  - Verify `is_non_lethal_npc_hit` clamps staged battles at 35% HP until `engaged_by_player` flips to `true`, after which the unit can die.
  - Verify `DefendedFactions` pulls nearby allied guards when a defended unit takes damage.
  - Verify player taunt, DoT tick, companion hit, and healing a friendly defender all set `engaged_by_player = true`, and verify an untagged NPC-versus-NPC kill awards zero quest credit or loot.
- **`viewer_combat` integration tests**:
  - Verify `WorldCommand::SetFaction` promotes an unarmed `AreaNpc` into a `sim::Unit` and flips `game.npc_attitudes` to `Hostile`.
  - Verify two encounter spawners `1.42 m` apart both enter `PendingAreaEnemies` without look deduplication.

### 6.2 Three live `.tor` archive traces through the compiled engine pipeline

Run all three traces under `systemd-run --user --scope -p MemoryMax=4G` through `tor faction-trace` and confirm in the compiled viewer.

#### Trace 1: Tython Gnarls cave (`tython_blockout`, `attack_of_the_flesh_raiders`)

- **Phase A (Step 8 Task 1 active, player enters the Gnarls cave)**:
  - All 5 spawners of `callef_flesh_raiders` (including the pair `1.42 m` apart at `(435.7, -73.7, -841.4)` and `(436.6, -73.7, -842.5)`) arm into `game.world.units` with `faction_id = 2335203698424887668` (`hostile1`), `npc_attitudes = Hostile`, red nameplates, and `[Melee]` bar.
  - All 13 cavern trash spawners (`gnarls_instance_flesh_raiders`) arm with `faction_id = 2335203698424887668` and `npc_attitudes = Hostile`.
  - Callef (`npc...callef`) starts friendly (`faction_id = -878620586690540766`, `npc_attitudes = Friendly`) and talkable.
- **Phase B (Conversation with Callef completes, Step 8 Task 2 "Defeat Callef" starts)**:
  - `wake_mission_targets` or Hydra `Set Faction` promotes Callef into `game.world.units` with `hostile = true`, `npc_attitudes = Hostile`, red nameplate and target ring, Level 2, 270 HP, and `[Hilt Strike, Lunge]`.
  - Defeating Callef sets `engaged_by_player = true` and ticks `missions.record_kill` cleanly.

#### Trace 2: Tython Gnarls staged skirmish (`e01_gnarls_staged01..04`)

- **Phase A (Ambient skirmish, player observing)**:
  - `gnarls_guard` (`faction_id = 1086966210362573345` `republic`) and `flesh_raider_hunter` (`faction_id = 2335203698424887668` `hostile1`) both arm into `sim::World`.
  - `World::opposes` returns `true` between them; `hyd...inst_combat_pistol_staged02` fires `On Enter Idle` -> `Set Callback Timer` -> `On Timer Callback`.
  - Neither unit dies while `!engaged_by_player` because `hostile1` lacks `deal_real_damage_to_npcs` and staged floor clamping keeps both alive above 35% HP.
- **Phase B (Player attacks `flesh_raider_hunter` or heals `gnarls_guard`)**:
  - `flesh_raider_hunter.engaged_by_player` becomes `true`, lifting the non-lethal floor.
  - Killing `flesh_raider_hunter` awards XP, loot, and quest credit; `gnarls_guard` fires `On Survive Combat` and returns to `On Enter Idle`.

#### Trace 3: Ord Mantell battlefield skirmish (`ord_resize`, `enc_battlers` and `e03_drelliad_village_staged_01..02`)

- **Phase A (Ambient battle at Mannett Point and Drelliad Village)**:
  - `mannett_point_battler` and `mannett_point_enforcer_droid` arm into `sim::World` with their archive `faction_id` values and engage each other via `World::opposes`.
  - `staged_mantellian_defender` and `staged_drelliad_defender` fight opposing separatists under non-lethal staged clamping while `!engaged_by_player`.
- **Phase B (Phased-out encounter check)**:
  - If an encounter in the area is hidden by `PhaseState`, its units stay parked in `Game::phased_units`, never trigger `World::opposes` or `DefendedFactions`, and never fire staged Hydra timers until activated.

---

## 7. Explicit legacy code audit, inferences, and open unknowns

### 7.1 Legacy code paths touched, replaced, or left unaudited

| Symbol and file | Current behavior | Planned disposition |
| :--- | :--- | :--- |
| `FactionTable::from_fields` (`crates/fmt_swtor/src/gom/known.rs:4199`) | Parses only Republic and Empire player attitudes. | **Extended** in `NFC-1` to parse opposing, defended, and real-damage fields. |
| `Alignment::opposes` (`crates/sim/src/pop.rs:23`) | Binary 5-variant alignment check where `Mob.opposes(Mob)` is `false`. | **Superseded** by `World::opposes` in `NFC-1`; retained only as fallback for synthetic `SimPopNpc` without `faction_id`. |
| `build_area_enemy_spec` and `mission_foe` (`crates/viewer_combat/src/armory.rs:4015-4060`) | Skips friendly/defender NPCs, drops empty ability bars, and misses `npc.*` kill targets. | **Updated** in `NFC-2` and `NFC-4`. |
| `WorldCommand::SetFaction` (`crates/viewer_combat/src/combat_input.rs:6058`) | Mutates `u.hostile` only on existing `sim::Unit` using string guesses; ignores `AreaNpc` and `npc_attitudes`. | **Replaced** in `NFC-3` with `FactionTable::by_name` lookup and `AreaNpc` promotion. |
| `clamp_non_lethal_hp` call site (`crates/sim/src/lib.rs:2441`) | Checks only attacker `Brain::non_lethal_floor_pct` and only sets `engaged_by_player` on direct player damage. | **Replaced** in `NFC-5` and `NFC-7` with dual-sided `is_non_lethal_npc_hit` and full player-intervention tagging. |
| `dress_area_npc_cached` and `dress_area_npc_prepared` look deduplication (`crates/viewer_bodies/src/lib.rs:2758, 2958`) | Deduplicates identical looks within `1.5 m`, dropping nearby encounter spawners. | **Restricted** in `NFC-2` to non-combat ambient spawners only. |
| `viewer_area::pop` (`crates/viewer_area/src/pop.rs`) | Drives synthetic Fleet `SimPopNpc` squads. | **Left unaudited** except verifying it stays compatible with `World::opposes` fallback. |

### 7.2 Explicit inferences and open unknowns

1. **Staged non-lethal HP floor percentage (`35%`)**: Archive faction packages record `chrFactionPackageDealRealDamageToNpcs` as a boolean rather than an exact floor percentage. Clamping non-lethal staged battles at `35%` HP is an OpenHero inference chosen to keep skirmishes visibly active without dying.
2. **NPC-versus-NPC aggro range cap (`18 m`) and arming proximity (`45 m`)**: Exact server perception cone angles and cross-faction leash distances are absent from client archives. Using `npcAggroPackage` capped at `18 m` for NPC-versus-NPC pulls and arming friendly defenders within `45 m` of opposing spawners is an OpenHero inference to balance authenticity and frame budget.
3. **Fallback strike kit for empty `fight.kit.bar`**: When a quest-flipped or staged NPC lacks `npcClassPackage` or `npcAbilityPackages` in client GOM data, synthesizing a basic melee or blaster strike is an inference so the NPC can still fight rather than standing inert.
4. **Faction-name string aliases in Hydra `Set Faction`**: Some older Hydra scripts pass shorthand tokens rather than exact `cbtFactionString` keys. Resolving exact `FactionTable::by_name` matches first and falling back to hostility keywords only on misses preserves compatibility while flagging unknown tokens in logs.
