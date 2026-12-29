# Co-op Networking, Multiplayer Cutscenes, & Pause Rules Design

> **Status on 29 December 2026: not started.** There is no `crates/net` and no network code. What exists is the base from section 1, and the rules for group loot rolls (`crates/viewer_combat/src/loot.rs`) and shared group experience.

Design plan for OpenHero's optional **2–4 player co-op** (expandable to 8 for Operations), built on OpenHero's existing deterministic `play::Intent` → `sim::World::step` pipeline, `World::hash()` desync checks, and `tor_vfs::package` mod fingerprinting (`docs/DESIGN.md §4, §6, §8, §10`).

---

## 1. Existing Determinism Foundation

OpenHero already has the core deterministic primitives required for lockstep co-op:
- **Unified intent stream (`crates/play/src/lib.rs:42`):** `play::Intent` abstracts keyboard/mouse, gamepad, Classic, Action, KOTOR Tactical, one-button rotation, and §16 umbrella abilities into one identical command type — peers can mix any control style freely.
- **Seeded deterministic sim (`crates/sim/src/lib.rs:427, 496`):** `World::rng` (SplitMix64 in `crates/sim/src/resolve.rs:250`) drives every combat, crit, dodge, and loot roll in fixed order inside `World::step(&mut self, intents: &[(EntityId, Intent)])`.
- **State digest (`crates/sim/src/lib.rs:1160`):** `World::hash(&self) -> u64` hashes unit state and `rng.0` for cheap desync detection.
- **Mod handshake diffing (`crates/tor_vfs/src/package.rs:57, 213`):** `Manifest::carries_sim` and `package::differing` already separate cosmetic mods from `affects sim` mods.

---

## 2. Networking Architecture (`crates/net`)

### A. Host-Relayed Deterministic Lockstep
- **Model:** Every peer simulates the full `sim::World` at 40 Hz (`25 ms`/tick). Clients send only compact `(tick, EntityId, Vec<Intent>)` packets to the host; the host collects all peers' intents for `tick`, sorts them deterministically by `EntityId`, and broadcasts the canonical tick frame `(tick, intents, optional_world_hash)`.
- **Bandwidth:** ~2–10 KB/s per peer even in dense combat with dozens of NPCs (zero NPC transform/FX replication over the wire).
- **Transport & Testing:**
  - QUIC (`quinn`) or reliable/unreliable UDP supporting LAN, direct IP, and optional relay traversal.
  - Built-in **loopback simulated-network harness** (configurable latency, jitter, packet drop) for automated deterministic CI soak tests without real sockets.

### B. Async Step Queue & Presentation-Clock Pacing
- Run `World::step` on an **async step queue** decoupled from the render frame rate, tracking relative `in_flight_ms` pacing so a peer on a slower CPU or lower FPS does not stall input responsiveness or drift behind the host.
- Apply an adaptive **1–3 tick (`25–75 ms`) input delay** based on smoothed RTT — masked naturally by `play::queue::Queue`'s 400 ms pre-GCD buffer.

### C. Session Handshake, Mod Verification, & Area Barriers
1. **Lobby handshake:** Peers exchange `(engine_version, install_content_hash, sim_mod_fingerprints)`.
   - **Cosmetic mods** (textures, shaders, wardrobe visuals, diegetic phase gates, enhanced character models) are allowed to differ freely.
   - **`affects sim` mods** (combat tuning, virtual items/quests, Lua/WASM sim scripts) must match; `package::differing` reports the exact mismatched package IDs on join failure.
2. **Two-phase area transition barrier:**
   - Host sends `PrepareArea { area_id, arrival, world_seed }`.
   - All peers run worker-threaded area loading behind the SWTOR loading screen and reply `AreaReady(peer_id)`.
   - Once all peers are ready (or a timed-out peer is dropped cleanly, preventing infinite black-screen deadlocks), host broadcasts `StartArea(tick)`.
3. **Mid-session join & desync recovery:**
   - Compare `World::hash()` every 20 ticks (`0.5 s`). On mismatch, log the exact tick and differing unit/RNG fields and allow host-initiated `WorldSnapshot` resync (`sim::World` + `rng` + active `quests::Log`).

---

## 3. Multiplayer Cutscene & Dialogue Roll Rules (`crates/swtor_story/src/cutscene.rs`, `crates/viewer_talk`)

### A. Group Conversations & SWTOR-Style Dialogue Rolls
- **Shared planetary / flashpoint conversations:**
  - All nearby peers enter the `cnv.*` stage together (each peer's character is placed on stage actor slots).
  - At each dialogue wheel node, peers submit a `DialogueVote { node_id, choice_idx }` within a configurable timer (default `30 s`, or `0` = wait for all).
  - Once all votes arrive (or the timer expires), `sim::World::rng` rolls `1..=100` per peer deterministically; the highest roll's character delivers their voiced line on camera for all peers.
  - **Credit & alignment:** The winning choice advances the shared group mission step, while each peer still earns Light/Dark alignment points for the option *they personally selected* (matching retail SWTOR).
- **Personal class stories (`DESIGN.md §10`):**
  - Guests enter as **spectators** (no wheel vote); only the host makes choices and receives class-story credit.

### B. Playback & Skip Synchronization
- Peers emit `LineFinished(node_id)` (or `SkipVote(node_id)`) as intents; `Director` advances to the next node once all peers finish playback or vote to skip, keeping camera cuts and voice audio synchronized across machines.

---

## 4. Multiplayer Pause Rules (`docs/KOTOR-TACTICAL-MODE-DESIGN.md`, `DESIGN.md §8`)

Host selects a `PausePolicy` at lobby creation:
- **`HostOnly` (default for Classic / Action):** Only the host may toggle pause (e.g., breaks or tactical planning).
- **`AnyPeerReady` (recommended for 2–4 player KOTOR RTwP co-op):** Any peer can press `Space` to pause; HUD displays *"Paused by \<Name\> — Press Space when ready"*, and the sim resumes after all peers mark `Ready` (with an optional 1–2 s unpause countdown).
- **Deterministic Auto-Pause:** When KOTOR auto-pause triggers (`enemy_sighted`, `low_hp`, `party_down`) are enabled in co-op, they evaluate strictly inside `sim::World::step` so every peer pauses on the exact same tick.

---

## 5. Co-op Loot & Save Ownership

- **Personal Loot (default):** On mob defeat, each engaged peer rolls independently from `sim::World::rng` using their own class smart-loot bias (`docs/LOOT-TABLES-RECONSTRUCTION-DESIGN.md`) — deterministic and conflict-free.
- **Need / Greed / Pass (optional for Boss/Artifact drops):** Timed vote intent resolved by `sim::World::rng`.
- **Save ownership (`SAVE-ROSTER-LEGACY-DESIGN.md`):** Each peer saves their own `saves/<char_id>/` folder locally (personal quests, XP, gear, alignment), while shared planetary world-state outcomes attribute the winning/participating character IDs.

---

## 6. Interaction with the Optimization Pass (`docs/OPTIMIZATION-AUDIT.md`)

- **`OPT-32` (`crates/sim` Indexing & Zero-Clone AI — CRITICAL):** Lockstep ticks run at 40 Hz on every peer; `OPT-32` keeps `World::step` sub-millisecond and guarantees deterministic iteration order (no `HashMap` iteration in `sim::World` or `ai::act`).
- **`RW-04` (Two-Level BVH Collision — HIGH):** Collision and `find_path` results must be bit-for-bit deterministic across peers and fast enough never to stall the async step queue.
- **`RW-10` & `OPT-22` (`crates/tor_vfs`):** Fast `package::scan` and `overrides::fingerprint` keep mod-list handshakes instantaneous even with dozens of active mods.
- **`RW-01` & `RW-05`:** Faster area loads directly shorten wait times at the two-phase `AreaReady` transition barrier.
- **`RW-08` (`main.rs` Split):** Decoupling `World::step` into an async step queue + dedicated `crates/net` crate keeps networking cleanly separated from Bevy's render schedule.

---

## 7. Suggested Rollout Order

1. **Phase A (pure Rust, unit-testable without SWTOR — alongside `OPT-32`):** Audit `crates/sim` for strict determinism (no unordered `HashMap` iteration), add `WorldSnapshot` serialization, and build the `crates/net` loopback simulated-network harness with `World::hash()` verification.
2. **Phase B (transport & barriers):** Implement QUIC/UDP host-relayed lockstep, `package::differing` mod handshake, async step queue pacing, and two-phase `AreaReady` barriers.
3. **Phase C (cutscenes, pause, & loot):** Wire group `DialogueVote` rolls, `LineFinished`/`SkipVote` sync, `PausePolicy` (`HostOnly` / `AnyPeerReady`), and co-op personal/Need-Greed loot.
