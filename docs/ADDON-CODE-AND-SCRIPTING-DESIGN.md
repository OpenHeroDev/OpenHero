# Addon Code and Scripting Design

> **Status (29 December 2026): a design, not built.** None of the four phases in [§8.1](#81-four-phase-implementation-plan) has started. The crates `addon_host`, `addon_lua`, `addon_wasm`, `openhero_addon_sdk` and `openhero_module` do not exist; they are proposals. The manifest reader rejects `api_version`, `capabilities`, `scripts` and `wasm` as unknown keys, so the example addons here do not load today.
>
> What exists is a bridge type for scripted menus, `crates/flash_hud/src/mod_script_api.rs`, which no script runtime uses. Some features listed in §7 were built into the engine instead, such as the action and tactical styles and the lightsaber parts. [`MODS.md`](MODS.md) describes what addons can do today.

This document specifies how OpenHero executes addon code across three runtime tiers. It extends the package manifest and overlay foundation in [MODS.md](MODS.md) (§1–§3) and the scripting architecture in [MODDING-SUPPORT-DESIGN.md](MODDING-SUPPORT-DESIGN.md) (§6 and §9).

---

## 1. Goals and Issue #92 Requirements

OpenHero needs addon code support that lets players install gameplay, interface, and visual extensions without patching the engine binary or corrupting saved games. Issue `#92` tracks the scripting, map, and content steps that follow the initial package and overlay system. Every runtime tier in this design satisfies five core requirements.

- **Explicit API versioning.** Every code addon declares an integer `api_version` in its `addon.txt` manifest. The host rejects addons whose declared `api_version` falls outside the supported range and reports a non-fatal `Notice` instead of guessing at broken interfaces.
- **Clean unload and save-file compatibility.** Removing or disabling an addon must never crash OpenHero or make an existing save file unreadable. Addon-owned items, quests, and persistent keys live in a namespaced addon storage block inside the save file. When an addon is absent, the engine ignores its orphaned records cleanly and logs a `Notice`.
- **Separation of cosmetic and simulation addons.** Client-only addons read game state and drive interface, audio, or visual effects without altering simulation outcomes. Gameplay addons declare `affects sim` and run only through deterministic simulation primitives.
- **Co-op handshake fingerprinting.** Every script and WebAssembly binary in an enabled package folds into that package's `u64` fingerprint in `crates/tor_vfs`. Co-op peers compare package sets through `package::differing` and identify any differing `affects sim` addon before lockstep play begins.
- **Fault and timeout isolation.** A runaway loop, out-of-memory allocation, or runtime panic inside an addon must never freeze the 40 Hz simulation loop or crash OpenHero. The host enforces hard memory and CPU budgets on every addon callback, disables the faulting addon, and records a diagnostic `Notice`.

---

## 2. Unified Host Architecture in `crates/addon_host`

Both the Lua runtime (`crates/addon_lua`) and the WebAssembly runtime (`crates/addon_wasm`) target one shared host crate named `crates/addon_host`. Sharing one host contract prevents API drift between languages and keeps `crates/sim` independent of any scripting dependency.

### 2.1 Shared Capabilities

Every code addon requests permissions through a fixed `Capability` enum in `crates/addon_host`. An addon receives only the host functions authorized by its declared capabilities.

| Capability | Access Granted | Requires `affects sim` |
|---|---|---|
| `sim` | Enqueue `SimCommand` mutations and read deterministic simulation RNG | Yes |
| `world_read` | Read unit stats, positions, abilities, inventory, and active area metadata | No |
| `ui` | Register custom panels, send Flash/Bevy UI events, and handle chat commands | No |
| `audio` | Trigger client sound effects and music cues | No |
| `fx` | Spawn client particles, screen shakes, decals, and visual overrides | No |
| `storage` | Read and write per-addon namespaced persistent key-value data | No |

### 2.2 Unified Event Model

The host dispatches game lifecycle and gameplay events through one `AddonEvent` enum. Both Lua callbacks and WebAssembly exports subscribe to the same event variants.

| Event | Trigger Timing | Domain |
|---|---|---|
| `OnLoad` | Addon initializes for the active install and profile | Lifecycle |
| `OnUnload` | Addon disables, reloads in dev mode, or shuts down | Lifecycle |
| `OnSimTick` | Fixed 40 Hz simulation tick advances (`TICK = 25 ms`) | Simulation |
| `OnUnitSpawn` | A player, companion, or NPC enters the active simulation world | Simulation |
| `OnAbilityCast` | A unit begins, completes, or interrupts an ability cast | Simulation |
| `OnDamage` | A strike resolves hit, critical, block, or healing values | Simulation |
| `OnUnitDeath` | A unit's hit points reach zero | Simulation |
| `OnAreaLoad` | An area finishes loading into the world | World |
| `OnTriggerEnter` | A unit crosses a named trigger volume | World |
| `OnConversationLine` | A dialogue line or reply node becomes active | Story |
| `OnChatCommand` | The player enters a slash command registered by the addon | Client |
| `OnUiEvent` | A custom Bevy panel or Flash menu emits an interface action | Client |

### 2.3 Command Queues and `SimAddonHost`

Addons never mutate `World` structs or Bevy ECS components directly during a callback. Instead, callbacks push typed requests into two bounded command queues owned by `crates/addon_host`.

1. **`SimCommand` queue.** Simulation callbacks enqueue deterministic actions such as applying a buff, dealing script damage, advancing a quest step, or issuing a companion order. The simulation loop drains `SimCommand` entries in package load order at a fixed point in each tick.
2. **`ClientCommand` queue.** Client callbacks enqueue interface updates, chat notifications, audio triggers, and particle spawns. The Bevy viewer drains `ClientCommand` entries on the main frame update.

`crates/sim` defines a small `SimAddonHost` trait with methods to emit `AddonEvent` values and drain queued `SimCommand` mutations. When no script runtime is active, `crates/sim` uses a zero-cost no-op implementation. When `crates/addon_lua` or `crates/addon_wasm` is active, the runtime adapter implements `SimAddonHost` without introducing Lua or Wasmtime dependencies into `crates/sim`.

---

## 3. Manifest Extensions in `crates/tor_vfs`

The package reader in `crates/tor_vfs/src/package.rs` extends `Manifest` with four optional keys for code addons. All existing `addon.txt` parsing rules from [MODS.md](MODS.md) (§2) remain unchanged.

```text
# example-meter/addon.txt
id example-meter
name Damage and Healing Meter
version 0.1.0
author OpenHero Contributors
description Displays live combat damage and healing totals.
api_version 1
affects cosmetic
capabilities world_read ui storage
scripts main.lua
```

| Key | Required | Meaning |
|---|---|---|
| `api_version` | When `scripts` or `wasm` is set | Positive integer matching the host API version supported by the addon. |
| `capabilities` | When `scripts` or `wasm` is set | Space- or comma-separated list of `Capability` names requested by the addon. |
| `scripts` | No | Relative path or bracketed list of Lua entry scripts inside the package folder. |
| `wasm` | No | Relative path to a compiled WebAssembly component file inside the package folder. |

### 3.1 Verification of `affects sim`

The manifest parser checks `affects` against `capabilities`, matching the existing `Manifest::carries_sim` verification in `crates/tor_vfs/src/package.rs`. If an addon declares `affects cosmetic` while requesting the `sim` capability, `tor_vfs` emits `PackageCosmeticButSim` and blocks `sim` capability grants. An addon that declares `affects sim` may use both `sim` and client capabilities.

### 3.2 Fingerprint Folding and Reload Behavior

`crates/tor_vfs` folds every declared `scripts` file and `wasm` binary into `Package::fingerprint` by hashing each file's normalized relative path and raw byte contents. Changing a single line of Lua or rebuilding a `.wasm` component changes the addon's `u64` fingerprint immediately.

Under normal play, toggling or modifying an addon that carries `scripts` or `wasm` sets `requires_restart` to `true` in `AddonCatalog`, because simulation state and active VMs cannot be safely swapped mid-session for all players. When the developer environment variable `OPENHERO_MOD_DEV=1` is set, `crates/addon_lua` polls active script timestamps at 2 Hz alongside `crates/tuning` and reloads modified cosmetic Lua scripts live without restarting the viewer.

---

## 4. Lua Addon Runtime in `crates/addon_lua`

Lua is the primary scripting tier for HUD widgets, combat meters, companion presets, conversation hooks, and lightweight gameplay rules.

### 4.1 Embedding Choice

`crates/addon_lua` embeds Lua through a vendored `mlua` crate rather than LuaJIT. OpenHero avoids LuaJIT because LuaJIT has no maintained 64-bit ARM support, lacks native 64-bit integer precision for SWTOR GOM node identifiers, and has had historical memory-safety risks under untrusted inputs.

Two `mlua` backends fit OpenHero's constraints, and the choice between them is recorded as an open decision in Section 8.2.

- **Lua 5.4.** Provides native 64-bit signed integers (`i64`), which represent SWTOR GOM node IDs and millisecond timestamps without precision loss.
- **Luau.** Provides built-in `sandbox(true)` isolation and fast typed execution, though all numbers use `f64`, which requires wrapping 64-bit GOM node IDs in opaque userdata handles.

### 4.2 VM Isolation and Stripped Standard Library

Each enabled Lua addon receives its own isolated `Lua` VM instance so global variables and metatables never leak between addons. Before loading any addon script, `crates/addon_lua` strips unsafe standard library modules and functions: `io`, `os`, `debug`, `package.loadlib`, `dofile`, `loadfile`, and raw `load`.

The host provides a custom `require` loader restricted to `.lua` files inside that addon's own package directory. Any path containing `..` or absolute prefixes fails with a `PackageBroken` notice.

### 4.3 Resource Caps and Deterministic Simulation

To guarantee fault and timeout isolation, `crates/addon_lua` enforces two hard limits on every VM instance.

- **Memory cap.** Each addon VM configures a hard byte ceiling via `mlua::Lua::set_memory_limit` (defaulting to 16 MiB per addon). Allocations past that limit fail cleanly inside Lua and unload the faulting addon with a `Notice`.
- **Instruction budget.** Each callback installs a VM execution guard (`set_hook` in Lua 5.4 or `set_interrupt` in Luau) that counts instructions per callback invocation (defaulting to 100,000 instructions per tick event). Exceeding the budget aborts the callback, records a timeout `Notice`, and disables the addon for the remainder of the session.

When an addon has the `sim` capability, `crates/addon_lua` enables deterministic mode. Wall-clock timers, `math.random` seeded from OS entropy, and unordered table iteration over host collections are unavailable. Scripts call `sim.rng()` for deterministic random numbers and receive host lists in sorted `EntityId` or `AbilityId` order.

### 4.4 Live Reload under `OPENHERO_MOD_DEV=1`

When `OPENHERO_MOD_DEV=1` is set, a background watcher checks modified times on active `.lua` files at 2 Hz. When a cosmetic script changes, `crates/addon_lua` fires `OnUnload` on the old VM, drops it, creates a fresh VM from disk, and fires `OnLoad`.

### 4.5 Worked Lua Example

An addon that logs recent conversation lines (`#152`) needs only `world_read`, `ui`, and `storage`.

```text
# conversation-log/addon.txt
id conversation-log
name Conversation Log
version 0.1.0
author OpenHero Contributors
description Records recent dialogue lines in a searchable panel.
api_version 1
affects cosmetic
capabilities world_read ui storage
scripts main.lua
```

```lua
-- conversation-log/main.lua
local history = {}
local MAX_LINES = 100

addon.on("OnLoad", function()
    local saved = storage.get("lines")
    if type(saved) == "table" then
        history = saved
    end
    ui.register_command("convlog", "Toggle the conversation log panel")
end)

addon.on("OnConversationLine", function(line)
    table.insert(history, {
        speaker = line.speaker_name,
        text = line.text,
        time_ms = line.sim_time_ms,
    })
    if #history > MAX_LINES then
        table.remove(history, 1)
    end
    storage.set("lines", history)
    ui.emit("conversation_log:updated", { count = #history })
end)

addon.on("OnChatCommand", function(cmd)
    if cmd.name == "convlog" then
        ui.toggle_panel("conversation_log_window", history)
    end
end)
```

---

## 5. Rust WebAssembly Addon Runtime in `crates/addon_wasm`

Distributed Rust addons compile to WebAssembly components rather than native shared libraries (`cdylib`). Rust has no stable native ABI across compiler versions, and Bevy ECS internals change across releases. A `cdylib` built against one compiler or OpenHero commit causes undefined behavior when loaded into another build, whereas a WebAssembly component remains ABI-stable, cross-platform, and memory-sandboxed.

### 5.1 Toolchain and WIT Component Model

Authors write Rust against `crates/openhero_addon_sdk` and compile to the `wasm32-wasip2` target using the WebAssembly Component Model. The host contract lives in `wit/openhero-addon.wit` and splits into two worlds that mirror the capability boundary.

- **`sim` world.** Imports deterministic `sim-commands`, `world-read`, and `deterministic-rng` interfaces, and exports `on-load`, `on-unload`, `on-sim-tick`, `on-unit-spawn`, `on-ability-cast`, `on-damage`, and `on-unit-death`.
- **`client` world.** Imports `world-read`, `ui`, `audio`, `fx`, and `storage` interfaces without simulation mutation access, and exports `on-load`, `on-unload`, `on-area-load`, `on-conversation-line`, `on-chat-command`, and `on-ui-event`.

### 5.2 Host Execution with `wasmtime`

`crates/addon_wasm` runs compiled `.wasm` components inside `wasmtime` using the Cranelift code generator. Cranelift is configured with portable x86-64 baseline features only, avoiding AVX2-only target flags so compiled code never emits AVX2 instructions on host machines where AVX2 is unsafe.

Each component instance runs inside its own `Store` with strict resource bounds.

- **CPU limits.** `wasmtime` fuel metering (or epoch interruption on a background ticker) caps the instructions executed per callback. Exhausting fuel traps the guest cleanly before it can stall a frame or simulation tick.
- **Memory limits.** `StoreLimits` caps linear memory growth per addon (defaulting to 32 MiB) and table growth.
- **Fault isolation.** Any WebAssembly trap, unreachable panic, or out-of-fuel error is caught at the host boundary, logged as a non-fatal `Notice`, and marks the addon faulted without affecting OpenHero or other addons.

### 5.3 Worked Rust SDK Example

An addon implementing melee cleave across enemies touched by a blade arc (`#144`) requires deterministic simulation logic and compiles to a `sim` world component.

```text
# melee-cleave/addon.txt
id melee-cleave
name Melee Blade Cleave
version 0.1.0
author OpenHero Contributors
description Melee attacks strike every enemy along the blade sweep.
api_version 1
affects sim
capabilities sim world_read fx
wasm melee_cleave.wasm
```

```rust
use openhero_addon_sdk::prelude::*;

#[derive(Default)]
struct MeleeCleave;

impl SimAddon for MeleeCleave {
    fn on_ability_cast(&mut self, ctx: &mut SimContext, event: AbilityCastEvent) {
        if !event.is_melee || event.reach_cm > 500 {
            return;
        }
        let targets = ctx.world().enemies_in_arc(
            event.caster,
            event.facing_deg,
            120,
            event.reach_cm,
        );
        for target in targets {
            if Some(target.id) != event.primary_target {
                ctx.sim().apply_cleave_strike(event.caster, target.id, event.ability_id, 50);
            }
        }
    }
}

openhero_addon_sdk::export_sim_addon!(MeleeCleave);
```

---

## 6. Native Rust Workspace Plugin Crates in `crates/openhero_module`

Some extensions need direct access to Bevy ECS schedules, custom WGSL shaders, custom render passes, 3D preview scenes, or cross-save file loading. Those features cannot run inside a sandboxed Lua VM or WebAssembly component without duplicating large parts of the engine across an FFI boundary.

`crates/openhero_module` defines the `OpenHeroModule` trait for first-party or workspace-compiled Rust plugins.

```rust
pub trait OpenHeroModule: Send + Sync + 'static {
    fn id(&self) -> &'static str;
    fn affects_sim(&self) -> bool;
    fn register_bevy(&self, app: &mut bevy::app::App);
    fn register_sim(&self, host: &mut dyn addon_host::SimModuleRegistry);
}
```

Each native module lives in its own workspace crate under `crates/` and connects to `crates/openhero/Cargo.toml` through an optional Cargo feature flag. Authors developing a module add one `--config profile.release.package.<crate>.incremental=true` line to `scripts/viewer-quick.sh` so incremental builds stay fast without rebuilding Bevy or external dependencies. Native modules still register an entry in the Addon Manager so players can toggle their runtime rules when enabled in the binary.

---

## 7. Mapping of OpenHero's 40 Open `addon` Issues

The table below assigns all 40 open `addon`-labeled GitHub issues to their recommended runtime tier and required host capabilities. Issue `#92` is the tracking issue for this framework architecture.

### 7.1 Framework Tracking

| Issue | Title | Tier | Capabilities |
|---|---|---|---|
| `#92` | Track the later addon framework steps: content, maps and scripts | Core Host | `addon_host`, `addon_lua`, `addon_wasm`, `openhero_module` |

### 7.2 Lua Addons (`crates/addon_lua`)

| Issue | Title | Tier | Capabilities |
|---|---|---|---|
| `#77` | Addon: let players recolor their ability effects | Lua | `world_read`, `fx`, `ui`, `storage` |
| `#123` | Addon: seasonal events at fitting moments in the story | Lua | `sim`, `world_read`, `ui`, `fx`, `audio`, `storage` |
| `#137` | Addon: let players use another class's ship | Lua | `sim`, `world_read`, `ui`, `storage` |
| `#138` | Addon: custom ship paint jobs, with a different default look for each class | Lua | `world_read`, `fx`, `ui`, `storage` |
| `#140` | Addon: let classes without the Force fight with vibroblades | Lua | `sim`, `world_read`, `ui` |
| `#142` | Addon: let any Force user use single, dual or double-bladed lightsabers | Lua | `sim`, `world_read`, `ui` |
| `#149` | Addon: slow motion on the last enemy of a fight | Lua | `sim`, `world_read`, `fx`, `audio` |
| `#150` | Addon: heavier-feeling critical hits | Lua | `world_read`, `fx`, `audio` |
| `#152` | Addon: a log of recent conversations | Lua | `world_read`, `ui`, `storage` |
| `#153` | Addon: a damage and healing meter | Lua | `world_read`, `ui`, `storage` |
| `#154` | Addon: low health and important effect warnings | Lua | `world_read`, `ui`, `audio`, `fx` |
| `#155` | Addon: search the inventory | Lua | `world_read`, `ui` |
| `#156` | Addon: keys for switching loadouts | Lua | `sim`, `world_read`, `ui`, `storage` |
| `#159` | Addon: choose how companions use their abilities | Lua | `sim`, `world_read`, `ui`, `storage` |
| `#160` | Addon: order companions to hold a spot or attack a chosen enemy | Lua | `sim`, `world_read`, `ui` |
| `#161` | Addon: show crew missions on the galaxy map, and send companions from there | Lua | `sim`, `world_read`, `ui`, `storage` |
| `#171` | Addon: bonuses for a close bond with a companion | Lua | `sim`, `world_read`, `ui`, `storage` |
| `#172` | Addon: skill checks in conversations, using existing dialogue only | Lua | `sim`, `world_read`, `ui`, `storage` |
| `#173` | Addon: companion banter while traveling, using existing dialogue only | Lua | `world_read`, `audio`, `ui`, `storage` |

### 7.3 Rust WebAssembly Addons (`crates/addon_wasm`)

| Issue | Title | Tier | Capabilities |
|---|---|---|---|
| `#108` | Addon: more natural speeder and mount handling, with optional flight | Rust WASM | `sim`, `world_read`, `fx`, `audio` |
| `#109` | Addon: livelier taxi rides, with regional taxis, passing traffic and companions aboard | Rust WASM | `sim`, `world_read`, `fx`, `audio` |
| `#139` | Addon: a shared ability tree and level-up system inspired by KOTOR | Rust WASM | `sim`, `world_read`, `ui`, `storage` |
| `#144` | Addon: melee attacks hit every enemy your blade passes through, not just your target | Rust WASM | `sim`, `world_read`, `fx` |
| `#163` | Addon: combos between the player and companions | Rust WASM | `sim`, `world_read`, `fx`, `audio` |
| `#170` | Addon: play pazaak in cantinas | Rust WASM | `sim`, `world_read`, `ui`, `audio`, `storage` |

### 7.4 Native Rust Workspace Plugins (`crates/openhero_module`)

| Issue | Title | Tier | Capabilities |
|---|---|---|---|
| `#76` | Addon: bring on-rails space combat into story moments | Native `OpenHeroModule` | `sim`, `world_read`, `ui`, `fx`, `audio`, `storage` |
| `#84` | Optional: add a KOTOR-style tactical combat mode | Native `OpenHeroModule` | `sim`, `world_read`, `ui`, `fx` |
| `#85` | Optional: bring your other characters along as companions | Native `OpenHeroModule` | `sim`, `world_read`, `ui`, `storage` |
| `#86` | Optional: let a player's characters share one galaxy | Native `OpenHeroModule` | `sim`, `world_read`, `ui`, `storage` |
| `#87` | Optional: more character creator choices, species and body sliders | Native `OpenHeroModule` | `world_read`, `ui`, `fx`, `storage` |
| `#88` | Optional: a companion screen styled as a camp | Native `OpenHeroModule` | `world_read`, `ui`, `fx`, `audio` |
| `#89` | Optional: restyle an NPC in the game and save it as an addon | Native `OpenHeroModule` | `world_read`, `ui`, `storage` |
| `#136` | Addon: use the Gravestone and other story ships as the player's ship | Native `OpenHeroModule` | `sim`, `world_read`, `ui`, `storage` |
| `#143` | Rework action mode around Guild Wars 2's action camera, with better ranged combat. This is now built into the engine with a switch for each rule ([design](ACTION-CAMERA-DESIGN.md)), and it is not tested in the game yet. | Native `OpenHeroModule` | `sim`, `world_read`, `ui`, `fx` |
| `#148` | Addon: photo mode | Native `OpenHeroModule` | `world_read`, `ui`, `fx` |
| `#151` | Addon: blaster shots leave scorch marks. Ordinary shots leave none in SWTOR ([note](LIGHTSABER-SLASH-MARKS.md)). | Native `OpenHeroModule` | `world_read`, `fx` |
| `#162` | Addon: an overhead tactical camera | Native `OpenHeroModule` | `world_read`, `ui` |
| `#174` | Addon: build your own lightsaber from parts | Native `OpenHeroModule` | `world_read`, `ui`, `fx`, `storage` |
| `#177` | Addon: build your own blaster from parts | Native `OpenHeroModule` | `world_read`, `ui`, `fx`, `storage` |

---

## 8. Phased Rollout Plan and Open Decisions

### 8.1 Four-Phase Implementation Plan

1. **Phase 1 (`addon_host` and `tor_vfs` manifest).** Implement `Capability`, `AddonEvent`, `SimCommand`, `ClientCommand`, and `SimAddonHost` in `crates/addon_host`. Extend `crates/tor_vfs/src/package.rs` to parse `api_version`, `capabilities`, `scripts`, and `wasm`, verify `affects sim`, and fold script/WASM bytes into `Package::fingerprint`.
2. **Phase 2 (`addon_lua` and first reference addon).** Add `crates/addon_lua` with isolated VMs, stripped stdlib, memory/instruction limits, and deterministic `sim` helpers. Ship one real reference addon such as the damage and healing meter (`#153`) or the conversation log (`#152`) to validate the `world_read`, `ui`, and `storage` paths end to end.
3. **Phase 3 (`addon_wasm` and `openhero_addon_sdk`).** Define `wit/openhero-addon.wit`, build `crates/openhero_addon_sdk`, and implement `crates/addon_wasm` on `wasmtime` with Cranelift portable baseline flags, fuel metering, and `StoreLimits`. Validate `sim` world determinism with a co-op test for an addon such as melee blade cleave (`#144`).
4. **Phase 4 (`openhero_module` and dev hot-reload).** Introduce `crates/openhero_module`, wire optional module features into `crates/openhero/Cargo.toml` and `scripts/viewer-quick.sh`, and enable 2 Hz `OPENHERO_MOD_DEV=1` live reload for cosmetic Lua scripts.

### 8.2 Open Design Decisions

- **Lua 5.4 versus Luau backend.** Lua 5.4 supports native 64-bit integers for SWTOR GOM node IDs directly, while Luau offers stronger built-in sandboxing at the cost of wrapping 64-bit IDs in userdata handles. The team must choose one backend before implementing `crates/addon_lua`.
- **Save-file cleanup policy for removed addons.** When a player removes an addon that added virtual items, quests, or persistent keys, OpenHero must decide whether to quarantine orphaned addon data in the save file (preserving it if the addon is re-enabled later) or provide an explicit "purge missing addon data" button in the Addon Manager.
