# Optional KOTOR-Style Tactical Mode Design

Design plan for an optional, opt-in **KOTOR-style real-time-with-pause (RTwP) tactical mode** (`docs/DESIGN.md §8`), built as another front end over OpenHero's existing deterministic `play` → `sim` pipeline.

## Status

Step 1 of [issue 84](https://github.com/OpenHeroDev/OpenHero/issues/84), the pause and the queue, is built, and so is the ability selector of step 4. Steps 2 (auto-pauses) and 3 (party), and the party portraits of step 4, are not. Where the plan below differs from this section, this section is right.

| Part | Where |
| :--- | :--- |
| The line of up to six orders, and the pause | `crates/play/src/tactical.rs` |
| Which order goes next, and when one is skipped | `crates/sim/src/tactical.rs` |
| Presses, the pause's clock, turning to the target | `crates/viewer_combat/src/tactical.rs` |
| The style and its controls | `CombatStyle` in `crates/input/src/options.rs`, `Profile::keyboard_tactical` and `gamepad_tactical` |
| The banner and the strip | `crates/openhero/src/flash/tactical_ui.rs` |
| The ability selector | `crates/openhero/src/flash/tactical_picker.rs` |

**The pause** stops Bevy's virtual clock, so the sim, animations, effects and walking people stop together. The camera uses the real clock. Changing the target counts at once, and a jump, a dodge or a cover order pressed while paused is forgotten. SWTOR's interface counts its cooldowns, cast bars and buffs by the real clock, so the time left of each is sent to it again ten times a second during a pause (`crates/openhero/src/flash/tactical_timers.rs`). Not yet checked in the running game: whether those timers look still.

**Blocked orders.** Each order keeps the target it was given. The first order is checked on every sim tick:

- The global cooldown, a cast of your own, a stagger and a silence hold the line for as long as they last.
- An order with a cast or channel that moving would break off waits until you stand still.
- An order is skipped at once if its target or its user is dead or gone, if the ability is unknown, or if it cannot be used in combat.
- An order whose cooldown has more than five seconds left is skipped at once.
- An action against an enemy within 40 m who is out of reach or out of sight makes the character walk there by itself, as in KOTOR, so a first action starts the fight (`sim::tactical::approach`). They walk in a straight line. A step of the player's own goes first, and Cancel Combat stops the walk.
- Anything else, such as resources, or a way to the enemy that brings the character no nearer, waits up to five seconds of game time and is then skipped. A stun or silence in between starts those five seconds again.

A skipped order shows the game's own message for that refusal. These rules are OpenHero's choice, not KOTOR's or SWTOR's.

**Autoattack.** KOTOR's characters go on attacking once a fight has begun, and SWTOR's do not. This style follows KOTOR. An ability used against an enemy, other than crowd control that damage breaks, makes that enemy the autoattack's (`sim::tactical::engage`). While nothing is lined up, the character then uses the class's own basic attack on that enemy each time it can be used (`sim::tactical::auto_attack`), at SWTOR's own cost, damage and global cooldown.

- Selecting an enemy, or being hit by one, does not start it. Selecting another enemy does not move it; attacking another one does.
- It holds off while the character moves, while the enemy is out of range or sight, and while the enemy is under crowd control that damage would break.
- The character follows an enemy who leaves the basic attack's reach or sight, up to 40 m away, and stops as soon as the attack reaches again (`sim::tactical::follow`). A blaster therefore keeps its distance, and a lightsaber closes in.
- It follows only an enemy the basic attack has reached since the last ability used. A Sorcerer who fights from afar is not walked into lightsaber range.
- When the player's own steps take the character out of reach, it does not walk back until the enemy is in reach again or an ability is used. It also stops after five seconds of coming less than a metre along, such as at a wall.
- It ends when the enemy or the character dies, when the fight ends, and with Cancel Combat. The fight goes on while any enemy is after the character, or the autoattacked enemy is after anyone, such as a companion. It does not pick another enemy.
- A lined-up action always goes first, after the global cooldown at most. That holds while the action waits for something else too, such as range.
- The option is `tactical_auto_attack` in `gameplay.txt`, on by default, and has no effect in the other styles.
- `auto_pause_queue_empty`, once built, should be off by default, because it would stop the fight just as the autoattack takes over.

### The interface's look

The interface has the arrangement of KOTOR's combat interface in OpenHero's own Bevy theme (`docs/DOCKED-BEVY-PANELS.md`, `crates/openhero/src/flash/ui_theme.rs`). It uses plain Bevy UI, not the sprites that part 2B planned. KOTOR's art and colours are not copied, and ability icons come from the player's SWTOR files.

- **The queue (built).** A bar of waiting actions points right into a larger box with the next action. The nearest action is the next one. A wide CANCEL COMBAT button is underneath.
  The slots are drawn like SWTOR's quickbar slots in a steel tray, the next action's name stands beside its box in gold, and the pause is a gold notice on a band that fades at both sides. Clicking an action cancels it. Not yet checked in the running game: how the strip sits beside SWTOR's own cast bar and quickbars (its height is one number, `FROM_BOTTOM`).
- **The ability selector (built).** The target's name and health stand over three cards side by side. They are drawn as SWTOR's name plates are: outlined text with nothing behind it over a thin bar, both in the plate's own colour (red for an enemy, yellow for one that fights only when attacked, green for the companion, blue for another friend). The bar's size and shine are estimates. A card is an icon with an arrow above and below to turn it, with no panel behind. The chosen icon has a glowing gold rim, and its name is under the cards.
  - Two cards stand over the target. The first holds weapon attacks that deal damage, and the second holds every other ability used on enemies.
  - Three more cards stand in the lower right corner of the screen, with or without a target. The first holds heals, defences and other abilities used on the player or an ally. The second holds the medpacs, stims and adrenals in the bag, one entry for each kind. The third holds toggles, which are the abilities with a modal group, and shows ON for one that is on. The cards list what is on the player's bar first, and then every other ability of the player's class. Passive abilities are left out.
  - The keys that choose a card go through all five. A key meant for a card over the target does nothing once that target has gone.
  - The target's cast or channel shows in a bar over its name: gold while an interrupt would stop it, and grey when nothing does.
  - It stands over the target's head, whose height is read from the body as it is drawn, and the target's name plate is hidden meanwhile. Where the top of the screen or the pause notice leaves no room, it stands beside the head instead. It holds still while the mouse is on it, and is not drawn while the target is out of view. It shows for a living hostile target, and for a friendly one in a fight or a pause.
  - A cooldown shows its seconds. An ability that cannot be used from here is dimmed, but can still be lined up.
  - An item waits in line like an ability and is then used by the bag's own rules, with the same messages. It is never sold, even with a vendor window open. When its stack is used up, another stack of the same item is used. A medpac, stim or adrenal clicked in the bag during a pause waits in line too. OpenHero has no rules for thrown items such as grenades yet, so the card leaves them out.
  - The style has two default interface presets (`crates/openhero/src/flash/tactical_layout.rs`), which are Tactical Default and Tactical Default Swapped. The game uses them only in this style, and only while the player has chosen no other preset for it. They hold some options of the shared interface preset at other values, and the shared preset itself is not changed. The player's frame, their effects and their companion's frame go to the lower left corner, the round minimap to the top left, the menu bar to the top right and the mission tracker under it. The utility buttons move up to stand over the three cards. The target's frame, its cast bar, the target of target and the combat sign are hidden. The first two quickbars are hidden too, and their keys go on working.
  - `tactical_quickbars` in `gameplay.txt` keeps those quickbars up in the default presets, and the strip then stands over them. A preset that the player chose for the style decides that itself. `tactical_swap_corners` puts the player's frame at the lower right and the three cards at the lower left, as KOTOR 2 does. The utility buttons then stay in their place. Both are off by default.
  - The Interface Editor opens on the default preset. It cannot be changed, so changes are saved as a new preset, which becomes the one of this style. The quickbars are back while the Abilities window is open.
  - Not yet checked in the running game: how these places look, and the group frames on the left, which are not moved and may meet the companion's frame.

---

## 1. Opt-In Controls & Core Gameplay Rules

Selectable in Options under **Combat style** (`Classic / Action / KOTOR Tactical`) or via `OPENHERO_COMBAT_STYLE=kotor` (parsed once in `Config`, `OPT-06`):

- **Zero-cost pause:** Because `sim::World` is deterministic and tick-driven, pausing (`Space` by default, or Pause button) simply skips `World::step` while keeping camera orbit/pan, target selection, party switching, and action-queue editing live. *(In co-op, pause requires host policy or unanimous peer toggle so lockstep stays intact.)*
- **Auto-Pause triggers** (individually toggleable in Options / `gameplay.txt`):
  - `auto_pause_enemy_sighted` — when a hostile first enters combat/aggro
  - `auto_pause_low_hp` — when any party member drops below a configurable HP % (default `30%`)
  - `auto_pause_queue_empty` — when the controlled character finishes their last queued action in combat
  - `auto_pause_target_defeated` — when the active target dies
  - `auto_pause_party_down` — when a party member is defeated
- **Per-character action queue:** Up to 4–6 queued abilities per party member, editable while paused or running, executing strictly through the standard `play` → `sim::World::use_ability` path (preserving 100% faithful SWTOR cooldown, GCD, cast, and resource rules).
- **Party control:** Click a party portrait or press `F1`–`F4` to switch `controlled_unit` (player + active companion, or player + §12 alt-character companions). Non-controlled party members execute their queued actions first, falling back to `ai::Brain` (or holding position when **Solo Mode** is toggled).
- **Optional §16 Umbrella Abilities:** Target-menu slots can either cycle concrete class abilities by category or bind to role-scoped umbrella abilities (`play::rotation`).

---

## 2. Attachment Points in Existing Code

### A. Multi-Step Queue & Tactical State (`crates/play`, `crates/sim`)
- **Extend `crates/play/src/queue.rs`:**
  - The rules of the action style are all off in this style. Cover spots, low cover and the ability wheel work in it, and a choice on the wheel is lined up like any other ([`ACTION-CAMERA-DESIGN.md`](ACTION-CAMERA-DESIGN.md)).
  - Keep `play::queue::Queue` (single 400 ms pre-GCD buffer) intact for Classic/Action styles.
  - Add `TacticalQueue` (a fixed-capacity ring buffer, e.g. `[Option<QueuedAction>; 6]`, zero heap allocations) storing `QueuedAction { press: Press, target: Option<EntityId> }`.
  - On each unpaused sim tick when `busy_until <= now`, `TacticalQueue::pop_ready()` emits the next `Intent` using the exact same `World::use_ability` path.
- **Pause & Auto-Pause Observer (`crates/sim` / `crates/play/src/tactical.rs`):**
  - Gate `World::step` on `!tactical.paused`.
  - Inspect `World::step` events (new combat engagement, HP threshold crossings, unit death, empty queue) to trigger `tactical.paused = true` and emit a short auto-pause reason (`PauseReason`) for the HUD banner.
- **Party Control (`crates/sim/src/lib.rs`, `crates/openhero/src/main.rs`):**
  - Track `PartyControl { active: EntityId, members: Vec<EntityId>, solo_mode: bool }`.
  - Route `input` intents to `party.active`, and let `ai::act` skip any party member that currently has a non-empty `TacticalQueue` (or is `party.active`).

### B. Sprite-Slice HUD (Minimal Bevy UI)

> Replaced: the interface uses Bevy UI and the shared theme instead. See "The interface's look" above. The table's party portraits are still to be built.

Instead of building a nested `bevy_ui` / Taffy flexbox hierarchy, render the KOTOR tactical interface on a dedicated 2D overlay camera (`Camera2d` + HUD `RenderLayer`) using **`Sprite` + `TextureSlicer` (nine-slice) quads** backed by the SWTOR UI art already loaded by `crates/viewer_hud/src/uiart.rs` from `data/ui/sprites.txt`, `data/ui/slices.txt`, and `data/ui/pictures.txt`:

| KOTOR HUD Element | Existing SWTOR Art Slice (`data/ui/*.txt`) | Layout & Interaction |
| :--- | :--- | :--- |
| **Target-Centered Action Carousel** (3–4 category cards above selected target: Attack / Special / Force-Tech / Buff-Heal) | `slot.frame` (`28x28` rounded slot) + `btn.icon.frame` (`9 9 9 9` nine-slice) + `tab.point` (`33x28` up/down cycle arrows) + ability `.dds` icons | Projected to target's screen position via `Camera::world_to_viewport` with a single `Transform` update per frame (clamped to screen bounds). Scroll/arrows cycle abilities in each card; click queues into active `TacticalQueue`. |
| **Active Action Queue Strip** (4–6 slots showing current + queued actions) | `frame.slots` + `slot.frame` + `tab.point` (active slot marker) + ability `.dds` icons | Anchored bottom-center/bottom-left in fixed screen-pixel coords. Click any queued slot to cancel it; shows live GCD/cast progress sweep via tinted `bar.hueable`. |
| **Party Portrait Cluster** (bottom-left character switcher) | `frame.portrait` (`151x144` metal ring) + live 3D portrait texture from `crates/openhero/src/portrait.rs` + `bar.health` + `bar.hueable` | Fixed screen-pixel coords; click or `F1`–`F4` switches `PartyControl::active`; displays active queued icon beside each portrait. |
| **Pause Banner & Auto-Pause Toast** (`PAUSED — Enemy Sighted`) | `window.body` (`9 9 9 9` nine-slice) + `btn.frame` (`9 9 9 9` nine-slice) + `row.strip` (`6 6 6 6`) | Shown top-center only while `tactical.paused` (or for 2 s on auto-pause). Uses `Text2d` with `SWTOREuro` TTF for crisp labels. |
| **Hit-Testing (Zero `bevy_ui` Required)** | Screen-space 2D AABB checks against sprite rects | One lightweight pointer system checks cursor pixel coords against the ~15–20 active sprite rectangles (`target_cards`, `queue_slots`, `party_portraits`, `pause_btn`), completely avoiding Taffy layout passes and `bevy_ui::Interaction` entity churn. |

- **Isolation:** Place the overlay renderer and input router in a dedicated plugin crate `crates/viewer_kotor/` (adding `--config profile.release.package.viewer_kotor.incremental=true` to `scripts/viewer-quick.sh`).

---

## 3. Interaction with the Optimization Pass (`docs/OPTIMIZATION-AUDIT.md`)

- **`OPT-03` (Bevy UI / Taffy layout thrashing — BYPASSED):** Because the KOTOR HUD uses `Camera2d` `Sprite` + `TextureSlicer` quads and direct screen-space AABB hit-testing instead of `bevy_ui::Node`, moving the target-centered carousel every frame updates only `Transform` (zero Taffy layout solver runs).
- **`RW-03` (Flash HUD Render Transport — BIG WIN):** While KOTOR tactical mode is active, `flash_hud`'s combat bars and Ruffle rendering can be suspended/hidden — avoiding Ruffle's 15–45 ms GPU→CPU→GPU readback and ~20 ms ActionScript VM cost while still rendering 100% authentic SWTOR `main_gfx` art directly on Bevy's GPU device.
- **`OPT-02` (Portrait Readbacks — DONE in `8bd4900`):** Party portrait rings reuse the one-shot portrait capture pipeline in `crates/openhero/src/portraits.rs` without per-frame readbacks.
- **`RW-01` (GPU-Compressed DDS):** `crates/viewer_hud/src/uiart.rs` currently decodes `main_gfx` `.dds` atlases on CPU to RGBA8 (`MAX_SIDE = 1024`). Once `RW-01` lands, UI sprite atlases can upload as BC3/DXT5 (`RENDER_WORLD`), cutting UI texture memory and load time.
- **`OPT-32` (`crates/sim` Indexing & Zero-Clone AI):** Multi-party queue checks and 40 Hz auto-pause triggers (`on_enemy_sighted`, `on_party_low_hp`) benefit directly from `OPT-32`'s `EntityId -> usize` index map and zero-clone `ai::turn`.
- **`RW-08` (`main.rs` Split):** Keeping tactical mode in `crates/play/src/tactical.rs` and `crates/viewer_kotor/` avoids adding to `crates/openhero/src/main.rs`.

---

## 4. Suggested Rollout Order

1. **Phase A (pure Rust, unit-testable without SWTOR):** Implement `TacticalQueue`, `TacticalState` (pause + auto-pause triggers), and `PartyControl` in `crates/play` + `crates/sim` alongside `OPT-32`.
2. **Phase B (SWTOR slice HUD):** Build `crates/viewer_kotor` using `viewer_hud::uiart::Art` (`slot.frame`, `btn.icon.frame`, `frame.portrait`, `window.body`, `tab.point`, `bar.health`/`bar.hueable`) on a `Camera2d` sprite layer with screen-space AABB hit-testing, suspending Flash combat panels when active.
3. **Phase C (Party & §16 Umbrella integration):** Wire companion / §12 alt-character party switching, Solo Mode toggle, and optional §16 umbrella-ability cards into the target carousel.
