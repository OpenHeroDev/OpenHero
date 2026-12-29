> [`ACTION-CAMERA-DESIGN.md`](../ACTION-CAMERA-DESIGN.md) replaced this plan on 29 December 2026.

# Action Mode Expansion Plan

This document outlines an extensive plan to expand, enhance, and refine Action Mode in OpenHero using Elder Scrolls Online as the primary reference. Every change in this plan is opt-in and stays behind the Action Mode toggle so that faithful Classic SWTOR gameplay remains unchanged.

---

## Design Principles and Compatibility Boundary

OpenHero keeps Classic SWTOR as the default experience, as recorded in `docs/DESIGN.md`. All new combat mechanics in this plan run only when `Rules::action` is enabled in `crates/sim/src/lib.rs`. Every simulation rule uses deterministic integer arithmetic and fixed ticks so co-op play and replays stay synchronized. All Action Mode timings, stamina costs, camera offsets, and targeting cones belong in a new tunable file (`data/tuning/action.txt`) wired through `crates/tuning/src/sets.rs` so gameplay balance can be adjusted without recompiling.

---

## Audit of Current Action Mode Gaps

Inspecting the current implementation reveals eight structural gaps between OpenHero's existing Action Mode and Elder Scrolls Online.

1. **Static camera rig.** The action camera in `crates/play/src/camera.rs` hardcodes a `0.6` metre right-shoulder offset with no left-shoulder swap, no vertical offset control, no smooth transition when toggling modes, and no sprint or dodge field-of-view response.
2. **Rigid character facing.** The sync system in `crates/viewer_combat/src/combat_input.rs` locks `g.facing` to `g.rig.yaw` on every frame, even while standing idle or exploring out of combat.
3. **Minimal reticle and visibility bug.** The reticle in `crates/openhero/src/scene_setup.rs` is a static `28` pixel white text glyph that gives no feedback for target allegiance, range, lock state, or stealth. The helper `update_reticle` in `crates/openhero/src/hud_bridge.rs` also does not check `g.rig.cursor_free`, so the reticle remains visible when the player frees the cursor.
4. **No reticle-driven world interaction.** Clicking in Action Mode attacks instead of picking world objects, and pressing `Action::Interact` picks the nearest NPC or placeable by raw distance in `crates/viewer_combat/src/combat_input.rs`. The player cannot aim the reticle at a specific door, terminal, vendor, or lootable corpse to see a contextual prompt and interact with it.
5. **Unoccluded targeting and 2D free-aim.** The candidate builder in `crates/viewer_combat/src/combat_input.rs` marks every living unit as `visible: true` without testing line of sight. Free-aim in `aim_for` flattens the look vector to horizontal yaw, and `World::along_with_min` in `crates/sim/src/lib.rs` hits only a single unit with no vertical check or melee cleave.
6. **Zero-cost block and instant-teleport dodge.** In `crates/sim/src/lib.rs`, `Intent::Dodge` teleports the unit `400` centimetres in a single tick with no stamina cost, no cooldown, and no invulnerability frames. `Intent::Block` covers all 360 degrees and can be held indefinitely with no resource drain.
7. **No light-attack, heavy-attack, bash, or break-free loop.** Holding Left Mouse Button only repeats the basic attack through `crates/play/src/repeat.rs`. There is no distinction between quick light attacks and charged resource-restoring heavy attacks, no bash interrupt while blocking, and no universal Break Free escape from crowd control.
8. **Limited telegraph readability and no bar swap.** Enemy telegraphs in `crates/viewer_combat/src/target_ring.rs` only draw red circles under ground-targeted casts. There are no yellow heavy-attack block cues, no red bashable-cast cues, and no compact Elder Scrolls Online style dual-bar layout for mouse-look and gamepad play.

---

## Phase 1 — Action Camera, Reticle, and Contextual World Interaction

This phase makes exploring, looking around, and interacting with the world feel native in Action Mode before adding new combat mechanics.

### Over-the-Shoulder Camera Rig Enhancements

Update `Rig` in `crates/play/src/camera.rs` and the camera evaluator in `crates/viewer/src/lib.rs` with the following features.

- **Configurable horizontal and vertical offsets.** Add `shoulder_offset` (default `0.55` metres, configurable from `-1.0` to `+1.0` metres) and `vertical_offset` (default `0.15` metres above `EYE_HEIGHT`) to `Rig` and `data/tuning/action.txt`.
- **Smooth shoulder swapping.** Add `Action::SwapShoulder` to `crates/input/src/lib.rs` so the player can mirror the camera between the right and left shoulder. Ease the active `shoulder` value toward the target offset at `10.0` per second so toggling modes or swapping shoulders never snaps the view.
- **Collision-aware shoulder compression.** When wall collision shortens the camera boom inside `2.0` metres in `crates/viewer/src/lib.rs`, scale the horizontal shoulder offset linearly down to `0.0` metres as distance approaches `0.7` metres. This keeps the camera centered cleanly when backing into tight corridors or transitioning into first-person view.
- **Dynamic field-of-view kick.** Add a smoothed `fov_offset` to the camera state in `sync` inside `crates/viewer_combat/src/combat_input.rs`. Widen vertical field of view by `+4.0` degrees during Action Sprint and `+5.0` degrees during Roll Dodge, easing back to the base `50.0` degrees over `0.25` seconds.
- **Out-of-combat camera freedom.** When the player is out of combat with weapons holstered, allow an optional setting (`action_free_orbit_ooc`) where moving turns the character toward the movement direction while standing still allows orbiting the camera around the character. Drawing a weapon, pressing an ability, or holding Block snaps the character back to the camera yaw.

### Multi-State Dynamic Reticle

Replace the placeholder text reticle in `crates/openhero/src/scene_setup.rs` with a layered UI reticle driven by a `ReticleState` snapshot updated each frame in `crates/openhero/src/hud_bridge.rs`.

- **Cursor-free visibility fix.** Hide the reticle whenever `g.rig.cursor_free` is true, including while holding `ShowCursor` (`AltLeft`) or toggling `FreeCursor` (`B`).
- **Allegiance and range coloring.** Draw the reticle white when looking at empty space, soft blue or green when aiming at a friendly NPC or companion, gold when aiming at an interactive object or lootable corpse, bright red when aiming at a hostile enemy within weapon reach, and muted dark red when aiming at a hostile enemy outside reach.
- **Target lock brackets.** Display crisp corner brackets around the center dot when the player has a soft target, and tighten those brackets with a distinct white diamond accent when the target is hard-focused or locked.
- **Attack and charge animation.** Expand the reticle ticks slightly on each light attack impact, and draw a subtle converging ring around the dot while charging a Heavy Attack so the player sees the exact full-charge release moment without looking away from the target.
- **Stealth detection eye.** When the player activates stealth (such as Smuggler, Imperial Agent, Shadow, or Assassin stealth), morph the reticle into an Elder Scrolls Online style eye that closes when hidden, half-opens when an enemy is suspicious, and widens when detected.

### Reticle-Driven Contextual World Interaction

Unify NPCs, corpses, chests, doors, terminals, vendors, and taxis under a center-screen reticle raycast when `g.rig.mode == Mode::Action`.

- **Center-screen hover evaluation.** Run the hover raycast in `crates/viewer_combat/src/combat_input.rs` from the viewport center whenever Action Mode has the cursor locked, using the same `Pick` priority order (`Unit`, `Corpse`, `Npc`, `Interactable`) and `play::interact::resolve_hover`.
- **Diegetic interact prompt.** Render a compact prompt directly below or beside the reticle whenever the reticle highlights an interactive entity within `6.0` metres. Show the bound key and action verb, such as `[E] Talk to Overseer Harkun`, `[E] Loot Flesh Raider`, `[E] Open Hangar Door`, or `[E] Use Terminal`. Tint the prompt grey when the object is between `4.0` and `6.0` metres away or `CursorState::Restricted`.
- **Reticle-first interact execution.** When the player presses `Action::Interact` in Action Mode, execute the action on the currently reticle-highlighted entity first (talking, opening vendor, looting corpse via `g.loot_request`, toggling door, or starting `g.interact_channel`). Fall back to nearest-in-reach proximity interaction only if the reticle is not pointing at an interactable object.
- **Automatic cursor handoff.** When an interaction opens a Flash HUD window (vendor, loot window, taxi map, inventory, character sheet, or Escape menu), free the cursor and hide the reticle immediately. When the last blocking UI window closes, restore cursor lock and the reticle automatically on the next frame without requiring an extra click.

---

## Phase 2 — Targeting, Aiming, and Ground Ability Ergonomics

This phase upgrades how Action Mode selects targets and aims abilities so combat feels accurate in both dense enemy packs and vertical terrain.

### Two-Stage Reticle Targeting and Line-of-Sight Filtering

Refine `crates/play/src/targeting.rs` and `candidates()` in `crates/viewer_combat/src/combat_input.rs`.

- **Line-of-sight and frustum checks.** Query `g.world.sight` when building `Candidate` entries so enemies behind walls, closed doors, or terrain ridges receive `visible: false` and can never be soft-targeted through solid geometry.
- **Stage 1 exact capsule raycast.** Cast a ray from the camera eye along `rig.forward()` against enemy bounding capsules (width `0.8` metres, height `1.9` metres). If the ray directly intersects a living visible hostile within `range`, select that enemy immediately.
- **Stage 2 magnetism cone with sticky decay.** If the center ray misses, fall back to `soft_target` with a tighter magnetism cone (`0.18` radians, about `10` degrees, reduced from the current `0.35` radians). Add a `grace_ms` timer (default `400` milliseconds) to `Soft` so a target that briefly slips out of the cone stays active during a swing or strafe, then clears cleanly once the timer expires instead of sticking indefinitely.
- **Target Focus (Elder Scrolls Online Tab Priority).** Split targeting priority into two clear states. Soft Target is the enemy currently under the reticle. Target Focus (assigned with `Tab` or `Action::LockTarget`) places a bright white highlight outline on one chosen enemy and gives that enemy priority whenever it is inside a generous `25` degree cone around the reticle, allowing the player to focus a healer or boss inside a crowded pack without locking the camera away from free look.

### 3D Free-Aim and Melee Cleave

Upgrade `aim_for` in `crates/viewer_combat/src/combat_input.rs` and `World::along_with_min` in `crates/sim/src/lib.rs`.

- **Full 3D aim direction.** Pass the full 3D unit vector `g.rig.forward()` inside `Aim::Facing` instead of zeroing the vertical component. Allow `World::along_with_min` to check vertical elevation difference (`±250` centimetres for melee, full 3D cone for ranged) and reject targets blocked by `self.sight`.
- **Melee cleave arc for basic and free-aim swings.** In Action Mode, allow untargeted melee `Aim::Facing` weapon swings to cleave up to `3` enemies inside a `90` degree frontal arc within melee reach (`400` centimetres), applying full damage to the primary target nearest the center line and `50%` splash damage to secondary targets in the arc. Keep ranged single-target abilities strictly single-target along a narrow `8` degree line.
- **Automatic soft-aim assist on ability cast.** When the player activates an ability with a valid soft target or Target Focus in range, orient the character smoothly toward that target without jerking the player's camera yaw.

### Quick Cast Ground Abilities

Eliminate the Left Mouse Button conflict for ground-targeted AoEs in Action Mode by adding a three-option `QuickCastGround` setting modeled directly on Elder Scrolls Online.

- **Off (Classic two-step).** Pressing the ability key arms the ground reticle, and pressing the ability key a second time or clicking confirms placement. Right-clicking or pressing `Escape` cancels placement.
- **Automatic (Press-and-release).** Holding the ability key displays the ground reticle at the camera ray's floor intersection, and releasing the key casts the ability immediately at that point.
- **On (Instant cast at reticle).** Pressing the ability key casts the ground ability immediately at the point where the reticle intersects walkable ground, clamped to `[min_range, max_range]`. If the player aims at the sky or past maximum range, project the point along the horizontal look ray at maximum range and snap it to the nearest walkable floor height via `walk.collision.floor_y_near`.

---

## Phase 3 — Action Stamina and Universal Defensive Mechanics

This phase builds Elder Scrolls Online's core defensive triangle (Block, Roll Dodge, Bash, and Break Free) on top of a dedicated resource pool so every defensive action has tactical weight.

### Action Stamina Resource Pool

Add an `ActionStamina` struct to `sim::Unit` in `crates/sim/src/lib.rs` that is active only when `self.rules.action` is true. Keeping Action Stamina separate from SWTOR's class resources ensures Jedi, Sith, Troopers, Agents, Smugglers, and Bounty Hunters keep their exact class rotation math while gaining universal action maneuvers.

- **Pool size and regeneration.** Give every player unit `1000` maximum Action Stamina (displayed as `100`). Regenerate `120` stamina per second out of combat and `85` stamina per second in combat, after a `500` millisecond regeneration delay following any stamina expenditure.
- **Pause during block and sprint.** Pause stamina regeneration while `u.blocking` is true or while Action Sprint is actively draining stamina.

### Directional Blocking and Timed Perfect Block

Refine `Intent::Block` and damage resolution in `crates/sim/src/lib.rs`.

- **Frontal block arc.** Check the angle between the defender's facing direction and the vector toward the attacker. Only attacks originating within a `180` degree frontal arc (`±90` degrees) are blocked. Flank and rear attacks bypass block and deal full damage.
- **Mitigation and stamina cost on hit.** Holding block costs no stamina on its own, matching Elder Scrolls Online. Absorbing a hit mitigates `50%` of blockable weapon damage (and `35%` of non-telegraphed Force or Tech single-target hits in Action Mode, while ground AoEs remain unblockable) and deducts `180` Action Stamina per blocked hit, with a `250` millisecond internal cooldown so multi-hit rapid flurries do not empty the bar instantaneously. If the defender lacks enough stamina to pay the hit cost, their guard breaks, `u.blocking` drops to `false`, and the blow lands unblocked.
- **Timed Perfect Block.** Record `block_started_at: Ms` when `Intent::Block(true)` begins. If an attack lands within the first `250` milliseconds of raising block, treat it as a Perfect Block: cut the stamina cost in half (`90` stamina), mitigate `75%` of the damage, trigger a crisp parry spark and chime, and immediately stagger and apply **Off-Balance** to any staggerable attacker using a `Defence::Staggers` heavy blow.
- **Block movement penalty.** Retain the `50%` movement speed penalty while blocking and ensure raising block cancels any active cast or channel immediately.

### Timed Roll Dodge, Invulnerability Frames, and Dodge Fatigue

Replace the single-tick `400` centimetre teleport in `crates/sim/src/lib.rs` with a proper timed dodge state on `sim::Unit`.

- **Roll duration and velocity curve.** When `Intent::Dodge { x, y }` succeeds, start a `500` millisecond dodge state moving in the normalized `(x, y)` direction (or backward if no movement keys are held). Cover `450` centimetres smoothly across the `500` milliseconds using a front-loaded ease-out curve, stepped through `Walk::collision` each frame so the player slides cleanly along walls and never teleports through geometry.
- **Invulnerability frames.** Grant `400` milliseconds of active dodge evasion (`dodge_iframes_until = now + 400`) during which direct melee strikes, ranged projectiles, and avoidable enemy attacks miss with `Event::Avoided { why: Avoided::Dodge }`. Persistent ground hazards still apply damage if the player finishes the roll inside them.
- **Snare immunity and cost.** Roll Dodge breaks active movement slows (though hard roots still prevent initiating a dodge) and grants `1000` milliseconds of slow immunity. Base stamina cost is `280` Action Stamina.
- **Dodge Fatigue.** Track a `dodge_fatigue_stacks` counter that increments on each roll and expires `4000` milliseconds after the last roll, matching Elder Scrolls Online. Each stack increases the stamina cost of the next roll by `+33%` (base `280`, second roll `372`, third roll `465`), discouraging infinite dodge spamming while keeping emergency double-rolls viable.
- **Optional double-tap movement dodge.** Add a gameplay setting (`action_double_tap_dodge`, off by default) in `input::options` so players who prefer Elder Scrolls Online's double-tap `W`/`A`/`S`/`D` dodge can enable it alongside the dedicated `Shift` / `RightBumper` dodge key.

### Bash Interrupt and Break Free

Add two new `Intent` variants to `crates/play/src/lib.rs` and `Action` bindings to `crates/input/src/lib.rs`.

- **Bash (`Intent::Bash`).** Triggered by pressing `Action::Attack` (Left Mouse Button) while holding `Action::Block` (Right Mouse Button), or via a dedicated `Action::Bash` keybind (such as Middle Mouse Button). Costs `160` Action Stamina, has a `600` millisecond cooldown, and strikes in a `350` centimetre frontal cone. Bash deals light physical damage, immediately interrupts any interruptible enemy cast or channel, and applies **Off-Balance** for `5000` milliseconds to interrupted staggerable foes.
- **Break Free (`Intent::BreakFree`).** Triggered by pressing Left Mouse Button and Right Mouse Button together while stunned, knocked down, or mezzed (or pressing `Action::BreakFree`). Costs `400` Action Stamina, immediately clears active stun, knockdown, and stagger timers on the player, and grants `4000` milliseconds of hard crowd-control immunity integrated with SWTOR's Resolve system.

### Combat Action Sprint

Extend `Action::Sprint` in Action Mode so holding the sprint key (default `ShiftLeft` when Dodge is moved to a separate key or double-tap, or `ShiftRight` / `LeftStick` click) increases movement speed by `+35%` even while in combat at a cost of `110` Action Stamina per second. Releasing the key or running out of stamina returns smoothly to normal run speed.

---

## Phase 4 — Light Attacks, Heavy Attacks, Weaving, and Off-Balance Counterplay

This phase transforms Left Mouse Button from a basic-attack repeater into Elder Scrolls Online's rhythmic light-attack, heavy-attack, and counterplay loop.

### Light Attack and Heavy Attack Input Split

Replace `play::repeat::Repeater` in Action Mode with a new `play::attack::AttackCharge` state machine while keeping `Repeater` available as an accessibility toggle ("Hold to repeat light attack").

- **Tap threshold (`250` milliseconds).** Pressing and releasing `Action::Attack` within `250` milliseconds queues a **Light Attack** (`Intent::LightAttack`). Light Attacks fire immediately on a dedicated `900` millisecond light-attack cooldown that runs independently of the `1500` millisecond global cooldown.
- **Hold-to-charge Heavy Attack.** Holding `Action::Attack` beyond `250` milliseconds enters the **Heavy Attack Charge** state (`Intent::HeavyChargeStart`). A full charge completes at `1200` milliseconds for melee weapons and `1400` milliseconds for ranged blasters or Force staves. Releasing between `400` and `1199` milliseconds fires a **Medium Attack** with scaled damage, while reaching full charge fires a **Fully Charged Heavy Attack** automatically (or on release, configurable).
- **Class-appropriate resource restoration.** Landing a Fully Charged Heavy Attack restores `15%` to `20%` of the player's SWTOR primary resource (restoring Force, Energy, or Ammo, building `3` Rage or Focus, or venting `18` Heat) and restores `150` Action Stamina. This ties Elder Scrolls Online's combat rhythm directly into SWTOR's class mechanics without breaking class identity.

### Light Attack Weaving and Animation Cancelling

Give Action Mode the crisp responsiveness that defines Elder Scrolls Online combat.

- **Light Attack to Ability weaving.** Firing a Light Attack deals its hit immediately on its wind-up frame and enters a brief visual follow-through. Pressing any GCD ability during the follow-through cleanly blends out the Light Attack recovery animation and starts the ability on the same tick, letting skilled players weave one Light Attack before each ability.
- **Defensive cancel priority.** Pressing `Block`, `Dodge`, or `Bash` immediately cancels Light Attack recovery, Heavy Attack charging, and non-instant ability casts so the player can react instantly to enemy telegraphs.

### Enemy Telegraphs and the Off-Balance State

Upgrade enemy combat cues across `crates/sim/src/lib.rs`, `crates/viewer_combat/src/target_ring.rs`, and `viewer_bodies`.

- **Three distinct telegraph types.** Extend `Event::Telegraph` in `sim` with a `TelegraphKind` enum:
  1. **Heavy Attack (`YellowSparks`).** Emitted when an enemy winds up a `Defence::Staggers` blow. Renders golden radiating charge lines around the enemy's weapon or hands to signal **Block**.
  2. **Interruptible Cast (`RedSparks`).** Emitted when an enemy casts or channels an interruptible ability. Renders red radiating sparks around the caster's torso to signal **Bash**.
  3. **Ground or Cone Hazard (`GroundArea` / `ConeArea`).** Emitted for ground AoEs and frontal cleaves. Renders a crisp red ground decal with a rising inner fill ring or wedge that reaches the outer border at the exact impact millisecond to signal **Roll Dodge** or **Move Out**.
- **Off-Balance status.** Add `off_balance_until: Ms` (duration `5000` milliseconds, with a `15000` millisecond immunity window afterward) to `sim::Unit`. An enemy becomes Off-Balance when the player blocks their `YellowSparks` heavy attack or bashes their `RedSparks` cast.
- **Exploiting Off-Balance.** Landing a Fully Charged Heavy Attack on an Off-Balance enemy deals `+40%` bonus damage, restores double the normal class resource and Action Stamina, and knocks down staggerable enemies for `2000` milliseconds.

---

## Phase 5 — ESO-Style Action Bars, Bar Swapping, and Gamepad Parity

SWTOR characters accumulate `20` to `30` abilities across multiple quickbars, which creates friction during mouse-look and gamepad play. This phase introduces optional compact bar ergonomics inspired by Elder Scrolls Online while preserving full SWTOR quickbar access.

### Dual 5+1 Action Bars and Bar Swapping

Add an optional **Action Bar Mode** (`Full SWTOR Bars` versus `ESO Dual 5+1 Bars`) in Preferences.

- **Front Bar and Back Bar.** When `ESO Dual 5+1 Bars` is enabled, map keys `1` through `5` to five primary ability slots and key `R` to one Signature or Ultimate cooldown slot. Bind `Action::BarSwap` (default `` ` `` / Grave or `Mouse4` on keyboard, `DPadLeft` on gamepad) to flip instantaneously between Bar A (slots `0..6`) and Bar B (slots `6..12`).
- **Per-discipline starter templates.** Automatically populate sensible Front Bar (single-target builders, spenders, execute, and gap-closer) and Back Bar (AoE, defensive cooldowns, cleanse, and utility) layouts from each class's loaded discipline package, while letting the player drag and rearrange slots freely when the cursor is freed.
- **Swap responsiveness.** Bar Swap has a `250` millisecond swap cooldown, cancels Light Attack recovery animations, and plays a crisp weapon-shift sound cue.

### Optional Umbrella Ability Slots

Implement the role-based umbrella slots outlined in `docs/DESIGN.md` as an opt-in helper for players using the `5+1` bar layout.

- **Data-driven role grouping.** Classify each class's loaded abilities from install effect metadata into player-facing roles such as Single-Target Burst, Area Damage, Execute (active below `30%` target health), Defensive Cooldown, Mobility, and Interrupt.
- **Smart slot resolution.** Placing an umbrella token on a `5+1` bar slot automatically fires the highest-priority ready ability in that role (for example, switching from a standard spender to an Execute when the target drops below `30%` health) through the exact same `Intent::Use` path as a normal key press.

### Elder Scrolls Online Gamepad Profile

Refine `Profile::gamepad_action()` in `crates/input/src/lib.rs` to match Elder Scrolls Online's proven console ergonomics.

- **Triggers and core actions.** Bind `RightTrigger` to Light and Heavy Attack, `LeftTrigger` to Block, `LeftTrigger + RightTrigger` to Bash, `LeftTrigger + South` to Roll Dodge, `South` to Jump, and `LeftTrigger + RightTrigger` while stunned to Break Free.
- **Abilities and Bar Swap.** Bind `West`, `North`, `East`, `LeftBumper`, and `RightBumper` to the five active bar slots, `LeftBumper + RightBumper` to the `6`th Ultimate or Signature slot, `DPadLeft` to Bar Swap, `DPadDown` to Interact, `LeftStick` to Sprint, and `RightStick` to Target Focus or Swap Shoulder.
- **Full menu navigation.** Allow `DPad` and `LeftStick` to navigate loot windows, vendor panels, and dialogue wheels cleanly without needing a mouse.

---

## Phase 6 — Animation, VFX, Audio, and Action HUD Polish

This phase connects every Action Mode mechanic to SWTOR's animation graphs, particle pipeline, Wwise audio banks, and HUD so the experience feels cohesive and tactile.

### Character Animation and Game Feel

Extend `crates/viewer_bodies/src/driven.rs` and `crates/viewer_bodies/src/lib.rs`.

- **Guard posture.** While `u.blocking` is true, drive the character's upper-body weapon guard or parry-ready pose and trigger `OverlayBlock` or `Parry` reactions on `Event::Blocked`.
- **Roll Dodge clip.** Trigger SWTOR's native dodge or roll clips (such as Scoundrel/Operative roll or melee evade animations where present in the body's `.aam` graph, with a fast crouch-dash fallback) scaled to the `500` millisecond roll duration.
- **Heavy Charge and Bash clips.** Blend a wind-up pose during Heavy Attack charging, release into a strong strike clip on full charge, and trigger a quick hilt-shove or melee-pommel animation on `Intent::Bash`.
- **Hitstop and micro-camera shake.** Apply a subtle `35` millisecond animation hitstop and a `1.5` degree damped camera kick on Perfect Block staggers, Bash interrupts, and Fully Charged Heavy Attack impacts against Off-Balance enemies.

### Visual Effects and Audio Cues

Wire audio through `crates/openhero/src/ui_sound.rs` and `crates/swtor_world/src/sfx.rs`, and effects through `viewer_bodies::fx`.

- **Block and Perfect Block feedback.** Spawn weapon-clash sparks or blaster-deflect flashes on `Event::Blocked`, accompanied by lightsaber clash or metallic impact sounds from SWTOR's Wwise banks. Play a distinct resonant chime on Perfect Block and Bash interrupts.
- **Telegraph emitters.** Attach lightweight yellow and red radiating spark emitters to enemies emitting `TelegraphKind::HeavyAttack` and `TelegraphKind::InterruptibleCast`, ensuring visibility on fully dressed SWTOR character meshes rather than only untextured capsules.
- **Stamina and dodge cues.** Play a subtle cloth/air whoosh on Roll Dodge, a low thud if the player attempts a dodge or bash without enough Action Stamina, and a distinct shatter sound and burst on Break Free.

### Optional Minimal ESO-Style Action HUD Layer

Keep SWTOR's Flash HUD fully available for menus, inventory, character sheet, and classic bars, while offering an optional **Action HUD Overlay** that declutters the screen during active play.

- **Dynamic bottom-center resource bars.** Display Health, Class Resource, and Action Stamina as three sleek horizontal bars above the `5+1` action bar. Fade the bars smoothly to low opacity when full and out of combat, and snap them to full visibility the instant combat begins or any resource is spent.
- **Top-center Target Bar and Compass.** Show the current soft target or Target Focus health bar, name, rank icon, active debuffs (including Off-Balance), and cast bar at the top center of the screen, directly beneath the planned top-center compass bar using SWTOR's `MapIcon` markers.
- **Synergy with Flash HUD.** When the player toggles the minimal Action HUD off, show the Action Stamina bar neatly docked beside SWTOR's native player frame so players using the full Flash HUD still see their block and dodge resource clearly.

---

## Configuration, Rollout Order, and Verification Plan

### Tunable Parameters and Preferences

Add an `ActionMode` tunable section in `crates/tuning/src/sets.rs` backed by `data/tuning/action.txt`, and expose player-facing toggles in `crates/input/src/options.rs` and the Flash Preferences bridge.

- **Camera settings.** Shoulder offset, vertical offset, shoulder side, dynamic sprint/dodge FOV toggle, and out-of-combat free-orbit toggle.
- **Combat settings.** Quick Cast Ground Abilities (`Off`, `Automatic`, `On`), Double-Tap to Dodge (`Off`, `On`), Hold to Repeat Light Attack (`Off`, `On`), and Action Bar Style (`Full SWTOR Bars`, `ESO Dual 5+1 Bars`).
- **HUD settings.** Reticle opacity, contextual interact prompt toggle, minimal Action HUD toggle, and top compass toggle.

### Recommended Implementation Order

Implement the plan in six focused worktrees or branches so every milestone is independently testable and easy to review.

1. **Milestone 1 (`feat/action-camera-reticle`).** Phase 1 camera offsets, shoulder swap, cursor-free reticle fix, multi-state reticle, and reticle-driven contextual interact prompts.
2. **Milestone 2 (`feat/action-targeting-aim`).** Phase 2 line-of-sight candidate filtering, two-stage ray-plus-cone targeting, sticky decay timer, Target Focus, 3D free-aim, melee cleave, and Quick Cast Ground Abilities.
3. **Milestone 3 (`feat/action-stamina-defense`).** Phase 3 Action Stamina pool, directional and timed block, collision-swept Roll Dodge with i-frames and Dodge Fatigue, Bash, Break Free, and combat sprint.
4. **Milestone 4 (`feat/action-attacks-telegraphs`).** Phase 4 Light and Heavy Attack split, resource restoration, weaving and defensive animation cancelling, yellow/red enemy telegraphs, and Off-Balance counterplay.
5. **Milestone 5 (`feat/action-bars-gamepad`).** Phase 5 Dual `5+1` Bar Swap, optional umbrella ability slots, and the refined Elder Scrolls Online gamepad profile.
6. **Milestone 6 (`feat/action-av-hud`).** Phase 6 animation clips, VFX/Wwise audio feedback, hitstop, and the optional minimal Action HUD and compass layer.

### Verification Strategy

Every milestone must pass both deterministic unit tests and live runtime traces across representative SWTOR classes before handoff.

- **Headless crate tests.** Run `cargo test -p play`, `cargo test -p sim`, `cargo test -p input`, and `cargo test -p openhero` to verify directional block arcs, Perfect Block timing windows, Dodge Fatigue escalation, i-frame evasion, Bash interrupts, Break Free Resolve integration, Light/Heavy charge thresholds, and Classic mode invariance (`Rules::action == false` produces identical results to `main`).
- **Live multi-class verification.** Test at least four archetypes in live areas (such as Korriban or Tython): a melee Force class (Jedi Knight or Sith Warrior), a ranged Tech class (Trooper or Bounty Hunter), a stealth class (Smuggler or Imperial Agent), and a ranged caster with ground AoEs (Sith Inquisitor or Jedi Consular). Confirm that reticle interaction opens doors, talks to NPCs, and loots corpses cleanly, that every telegraph triggers its expected counterplay, and that toggling back to Classic mode leaves no lingering stamina bars, reticle glyphs, or locked cursors.
