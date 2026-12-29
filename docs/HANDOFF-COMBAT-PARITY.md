# Handoff: combat parity, Phase 2

> This is a record, not the current state. Each section describes the code on its own date, so an earlier section can call something open that a later one closed. Some crates have been split since, so a file may have moved. Current docs: [the parity plan](combat-parity-plan/README.md), [Status](STATUS.md), [How combat and movement work](GAMEPLAY.md) and [Action camera design](ACTION-CAMERA-DESIGN.md).

This note records where the combat parity work stood on 18 December 2026,
with later sections for the work done on 20, 21, 22 and 29 December 2026.
WP-2.8 was finished on `main` on 18 December, more of WP-2.7 and WP-2.9 was
done on 20 December, and WP-2.9 was closed out on 21 December.
The plan itself is `docs/combat-parity-plan/plan.json`, and its progress
section is `docs/combat-parity-plan/README.md`. This note says what the
last session did, what it inferred, and what the next session should pick
up.

## Where the plan stands

- All seven Phase 1 work packages, WP-1.1 through WP-1.7, are
  implemented.
- All Phase 2, Phase 3, Phase 4, and Phase 5 work packages (35 of 40
  total) are implemented as of 22 December 2026 (`feat/combat-parity-finish`,
  commits `c1fa121..efd3e1a`). Phase 6 (`WP-6.1` through `WP-6.5`) remains
  `blocked_ssd2`.
- No work package is verified yet. A package is verified only after it
  has been compared with combat in the live game.
- Of the 229 in-scope findings, 191 are resolved, 1 is in progress
  (`AE-U02`) and 37 are blocked on the retail install (`requires_ssd2`).

## 29 December 2026: cover spots and the action style's rules

**Nothing in this section has been tested in the game yet.**
`ACTION-CAMERA-DESIGN.md` describes the whole change.

- **`AE-M06`, cover spots.** The sprint of 22 December added natural cover to
  the sim, but no area gave it any cover points. Now
  `crates/swtor_world/src/cover.rs` reads them from the area's room files, and
  the game loads them when the player enters an area.
- **The roll.** A Sniper or a Gunslinger rolls to the nearest reachable spot
  within 15 m. In the action camera they roll to the spot at the crosshair, and
  can go from one spot to another.
- **Animations, sound and dust.** Characters with a pistol, two pistols or a
  rifle use SWTOR's own cover poses, dive rolls and cover shots. The roll plays
  SWTOR's own slide sound and dust.
- **Low cover.** An enemy has to see a unit in cover at 0.8 m above the ground
  instead of 1.5 m, so a crate or a low wall hides it. The unit's own sight and
  its allies' sight stay at 1.5 m.
- **The action style.** The single rule switch is gone. `sim::Rules` has ten
  separate switches, and blocking now lets 50% of weapon damage through instead
  of 25%.

These values are inferred, because the game files do not hold them:

- the 15 m range, the roll speed of 20 m a second, and the limits of 0.25 and
  0.75 s
- the protected angle of 90 degrees to each side of the spot's front, and the
  20% defense of a natural spot
- the clear way at 50 cm above the ground
- the height of 0.8 m at which an enemy sees a unit in cover
- the size of an exclusion box, which is 1 m to each side times its scale
- the rule that an exclusion scaled by more than 100 removes all cover from its
  area
- keeping manual points and points with a width of zero

The test `cover_live` ran the roll, the protected side and the line of sight on
Tython's real walls. `ACTION-CAMERA-DESIGN.md` has the results. The first things
to check in the game are the roll, the direction a spot protects, and the poses.

The older sections below say in several places that `AE-M06` is open. They
describe the state on their own dates.

## 22 December 2026 completion sprint (`feat/combat-parity-finish`)

Fourteen commits (`c1fa121..efd3e1a`) resolved the remaining 19 non-SSD2
findings across Phase 1, Phase 2, and Phase 3:

- **Phase 1 stats, gear, tooltips, and NPC stats (`c1fa121`, `0f93119`,
  `ade6010`, `720ba8f`, `60baa02`, `efd3e1a`):** Resolved `SM-D13`,
  `SM-M02`, `SM-M08`, `SM-M09`, `SM-M10`, `SM-D02`, `SM-D12`, `SM-D14`,
  `SM-M14`, and `SM-M15`. Added item modification slot assembly, mid-cap
  level interpolation (`51..79`), level sync and planetary stat caps,
  account legacy and companion stat bonuses, guild perks and class buffs,
  equipped mainhand weapon damage lookup in `player_kit_with_weapon`,
  shield generator tooltip stats, NPC toughness armor-weight scaling,
  internal/elemental damage-reduction distinction, and Soresu/Ion armor
  rating scaling before diminishing returns.
- **Phase 2 combat simulation, auras, conditions, telegraphs, CC, and
  natural cover (`68145a7`, `6beb1b3`, `6e720bf`, `ab8df9e`, `f5ae650`):**
  Resolved `AE-D04`, `SM-M03`, `AC-M06`, `AC-D02`, `AE-M09`, `AC-M04`, and
  `AE-M06`. Scaled periodic ticking aura durations and intervals by
  alacrity unless `effIgnoreAlacrity` is set, enforced `by_tag` and
  `multi_target` stack caps on new applications, deferred `IsEnemy` /
  `IsFriend` and VFX state conditions to runtime, dispatched hostile
  cone and ground-sphere AoE telegraphs in classic mode, added pacify and
  ability lockout crowd control, and added natural cover points with
  roll-to-cover, directional frontal protection, and cover conditions.
- **Phase 3 Sprint aura and `ClassRoster` cleanup (`8b0629a`, `71837a2`,
  `cca91a1`):** Resolved `AC-D14` and `CR-D11`. Modeled Sprint as an
  out-of-combat aura and cancelled class rest channels on entering
  combat. Removed static `CLASS_KITS` from `arsenal.rs`, backed
  `class_kit` / `advanced_kit` and `input::options` with `ClassRoster`
  once loaded, and normalized `dis.powertech.firebug` to `pyrotech`.

### Explicit inferences from the 22 December 2026 sprint

- `AE-D04` and `SM-M03`: Alacrity scales periodic ticking auras
  (`def.tick.is_some()`) on both tick interval and total duration when
  `!ignore_alacrity`; non-ticking timed buffs, debuffs, and stuns keep
  base durations.
- `AC-M06`: At `max_stacks`, `multi_target` evicts one stack from (or
  expires) the oldest active matching instance so the aura moves to the
  new target; `by_tag` refreshes duration on an existing matching tagged
  aura without adding another instance past cap.
- `AC-M04`: Because no pacify or disarm GOM action IDs were found in
  client data, `pacify` and `lockout_abilities` / `lockout_tags` are
  modeled in `sim` reusing `Refusal::Silenced` and `Refusal::Locked`.
- `AE-M06`: Natural cover search radius (`1_500` cm), roll speed
  (`2_000` cm/s, `250..=750` ms), and frontal arc (`+/-90` deg) are
  inferred because server cover geometry rules are absent from the client
  binary; cover ability conditions reuse `Refusal::Locked`.
- `AC-D14`: Out-of-combat regen constants in `sim::tuning` remain server
  estimates; Sprint stays on the buff bar as a permanent
  `out_of_combat_only` aura whose speed bonus suspends in combat and
  resumes out of combat.
- `CR-D11`: `LOADOUTS` and `DISCIPLINES` remain in `input::options` as
  pre-install fallback arrays so unowned callers continue to compile;
  at runtime `ClassRoster::load` overrides them via `set_roster`.
- `SM-D02`: `player_kit_with_weapon` falls back to `player_weapon` when
  no mainhand item record is equipped or resolvable.

### Verification results (`feat/combat-parity-finish`)

All release unit tests and the viewer build passed in `kjk-dev` with
`CARGO_TARGET_DIR=target-box`:

- `input`: 34 passed, 0 failed.
- `fmt_swtor`: 352 passed, 0 failed, 1 ignored.
- `swtor_prep`: 74 passed, 0 failed.
- `sim --lib`: 246 passed, 0 failed.
- `swtor_combat_data --lib`: 119 passed, 0 failed, 3 ignored.
- `swtor_world --lib`: 328 passed, 0 failed, 2 ignored.
- `flash_hud`: 59 passed, 0 failed, 7 ignored.
- `openhero` (`flash::discipline` and `flash::char_stats`): 13 passed,
  0 failed.
- `scripts/viewer-quick.sh -j4`: exited 0.
- `python3 docs/combat-parity-plan/validate.py`: exited 0.

The retail install is now mounted on SSD2. Findings marked
`blocked_ssd2` that need only the game data can be worked on now.
Findings that need live combat logs are still blocked.

## Where the truth lives

The game client's executable holds almost no combat rules. A search of the
whole decompiled client found no pushback, cooldown, alacrity or queue
logic. The client asks the game's compiled scripts whether a character is
casting. For Phase 2, the reference is the game data: the ability and
effect records, their flags, their tooltip tokens and the global combat
table. The probes below read that data.

## WP-2.3: channels, pushback and shared cooldowns

These changes were merged into `main` from the `combat-p2/exec` branch.

### Channels

- A channel runs for its whole channel time (`ablChannelingTime`). It
  ticks once at every whole tick interval (`effTickInterval`) up to its
  end.
- When the sub-effects that tick also fire on apply, the channel ticks
  once more at its start. Telekinetic Throw and Force Lightning therefore
  hit 4 times over 3 seconds, at 0, 1, 2 and 3 seconds. Forcequake and
  Force Storm fire on ticks only, so they hit 3 times, at 1, 2 and 3
  seconds.
- Each tick lands the ticking effect's full amount. The old code divided
  the amount by the number of ticks, so channels did a third to a ninth of
  their damage. Force Lightning's tooltip multiplies its 0.69 coefficient
  by 4, which shows the amount is one tick's.
- The tooltip multipliers (`ablDescriptionTokenMultiplier`) match these
  tick counts for 45 of the 56 player channels in the install.

### Cast pushback

- Damage pushes a cast back only when the ability sets
  `ablUsesSpellPushback`. The install sets it on 65 player casts, such as
  Disturbance, Snipe, Crushing Darkness and Power Shot, and on no player
  channel.
- One hit pushes the cast back 500 ms, and a cast can be pushed back
  1000 ms in all. The game's global combat table holds both numbers, as
  `ablPushbackBase` and `ablPushbackLimit`.
- A caster in cover is not pushed back. Taking cover, Psychic Barrier,
  Polarity Shift, Energy Shield and Reactive Shield all set the pushback
  stat (`STAT_abl_time_pushback_modifier_percentage`, stat 249) to 1.0.
  The sim reads the stat as the share of each push that is taken away.

### Shared cooldowns and alacrity

- Using an ability also cools every ability that lists one of its shared
  cooldown timers (`ablCooldownTimerSpecs`), for the used ability's
  cooldown. Shiv and Veiled Strike, Backstab and Lethal Strike, Crushing
  Darkness and Demolish, Series of Shots and Penetrating Blasts, and
  Unload and Blazing Bolts each hold the other.
- An ability with `ablIgnoreAlacrity` keeps its base cast, channel, global
  cooldown, cooldown and charge recharge at any alacrity. These include
  the 15 second rests, Force Barrier, Force Speed and the interrupts.

### The ability queue

- A press of an ability that is off the global cooldown, such as an
  interrupt, now goes through the ability queue.
- When no cast or channel is running, the press fires at once, and a
  press already held for the global cooldown stays held.
- During a cast or channel, the press is held if the cast ends within the
  queue window. It fires when the cast ends, and it never waits for the
  global cooldown.

### Inferences to confirm

- A shared cooldown timer has no length of its own in the data. OpenHero
  holds the linked abilities for the used ability's cooldown.
- The pushback stat at 1.0 is read as full immunity to pushback. A QA test
  record named `pushback_resist` sets the same 1.0, which supports that
  reading.

### Known gaps left by WP-2.3

- Two kinds of channel disagree with their tooltips. The 1.5 second
  discipline versions of Telekinetic Throw and Force Lightning count 2
  ticks, but their tooltips say 4. Force Choke and Force Stasis tick on
  their 4 second stun effect, and their tooltips say 3.
- The sim never speeds aura durations or ticks up with alacrity. The
  effect flag `effIgnoreAlacrity` therefore has nothing to switch off yet.
  Finding `AE-D04` stays in progress for that reason.
- A talent that shortens one ability's cooldown (`move_cooldown`) does not
  shorten the cooldowns it holds on linked abilities.
- A discipline's kit holds both the base ability and the discipline's
  replacement, such as both Shiv and Veiled Strike. The shared timers keep
  them consistent, but the bar should show only the replacement. WP-3.3
  covers loading discipline packages properly.
- Finding `AE-U02` stays in progress. The data answers the tick rule, but
  live combat logs have not confirmed the server's tick offsets.

### How it was checked

- The unit tests for `sim`, `swtor_prep`, `play`, `fmt_swtor`,
  `swtor_world` and `openhero` pass. New tests cover full-length channels,
  pushback with and without the flag, cover and the pushback stat, shared
  cooldown groups, and abilities that ignore alacrity.
- The `swtor_world` test `live_dye_matte_black_vulcan_black_and_look_sliders`
  fails, as it did before this work.
- Real kits for the Sorcerer, Sage, Operative, Sniper and Mercenary were
  built from the install with the game's own kit builder, loaded into the
  sim, and used against a target. The traced hit times, pushback, cover
  and shared cooldowns matched the rules above.

## WP-2.6: projectile timing

These changes are on the `combat-p2/exec` branch.

### The client's rule

- The client's event script keeps every combat event that names a
  projectile's transaction. When the projectile is in flight, the event is
  attached to it and plays when the projectile collides. When the event
  arrives before its projectile launches, it waits for the launch.
- Each waiting event also has a deadline, and a 1-second timer plays any
  event past its deadline. The length of that deadline is a constant in the
  script's data section, which the decompiled script does not show.
- The server's travel time reaches the visual effects through the
  `ServerTravelTime` script binding, so the effects can match it.

### What OpenHero does now

- The sim still lands a projectile's damage at its own flight time.
  Health, threat, the combat log and the chat's combat lines change then.
- `viewer_bodies::held_hits` holds what the player sees of a landing
  whose ability has a sim flight or launches a projectile from its
  scripts. That is the target's hit scripts, its reaction, a death the
  landing caused, the resisted sound and the damage numbers.
- The landing's result goes to the use's scripts at once, through a cue
  that carries only the result (`HitPart::Result`). The client knows the
  result before launch, and some launch steps choose by it.
- A held landing is released when a projectile of the same caster and
  ability lands on one of its targets, oldest landing first. It is also
  released when nothing is coming: no projectile in flight, and no use of
  that ability still waiting to launch one.
- A released reaction plays at once, because the bolt has already reached
  the body.
- The flytext's own wait for the bolt is removed. It now shows held
  landings when they are released.
- When the sim clock goes back, as on an area load, every held landing is
  dropped.

### Inferences to confirm

- A landing whose projectile never launches is shown after 6 seconds. This
  is the client's longest flight of 5 seconds plus the 1 second it keeps a
  constant-time projectile. The client's own deadline was not found.
- A bolt that lands before the sim's hit waits 2 seconds for that hit.
- OpenHero's fight has no transaction numbers, so landings are matched to
  bolts by caster, ability and target. A channel whose script fires more
  bolts than the sim lands ticks can release a later tick early.

### Known gaps left by WP-2.6

- The sim works out a hit's result when it lands, not when the ability is
  used. The use's scripts therefore get the result late when the sim's
  flight is slower than the visual bolt.
- The visual bolt does not read the sim's travel time. The
  `ServerTravelTime` binding still sets only durations named after it.

### How it was checked

- The new `held_hits` tests cover holding, release on collision and on
  timeout, a bolt that lands first, a bolt at another target, oldest-first
  release, the 6-second limit and a rewound sim clock.
- `flight_impact_matches_oracle_transaction` runs a real sim flight of
  300 ms against an oracle bolt of 0.5 seconds. The hit shows on the step
  the bolt collides, after the sim has landed it.
- The unit tests for `sim`, `viewer_bodies` and `openhero` pass.
- It has not been run in the game yet.

## WP-2.5: casting while moving, silence, modal toggles and the focus key

WP-2.5 is on the branch `combat-p2/cc`, which sits on top of
`combat-p2/exec` (WP-2.6).

### What the game does

- The client's ability-use check script refuses an ability with the
  result "caster silenced" when its user is silenced and the ability
  lacks `ablUseableWhileSilenced`. It does not look at the attack type,
  so a silence stops every ability without the flag. Silence is effect
  action 162. In the game data, only enemy, boss and event effects use
  it.
- `ablModalGroup` groups abilities that are toggles. Only one member of
  a group is on for a user at a time. Every Guard shares one group, and
  each class's stealth has its own group. Mounts share one group,
  companions share one, and Phase Walk, Hololocate and High Noon share
  one.
- Six player abilities carry `ablCanCastWhileMoving`, and all six are
  channels: Deadly Onslaught, Force Choke, Cascading Debris, Depredating
  Volts, Artillery Blitz and Force Stasis.
- Among player abilities, only the Sage's and the Sorcerer's Force
  Barrier carry `ablUseableWhileSilenced`.
- The game's default bindings are in the input binding registry. They
  put Target Self on F1, Target Group Member 1 to 4 on F2 to F5, Swap
  Focus and Primary Target on Alt+F, Assist Focus Target on Ctrl+F and
  Focus Target Override on End.

### What OpenHero does now

- `check_ready` refuses a non-exempt ability with `Refusal::Silenced`
  while its user is silenced. It refuses a grounded-caster ability with
  `Refusal::NotGrounded` while its user is airborne. The viewer sets the
  player's `airborne` flag from their movement each step.
- A silence aura comes from effect action 162. It sends
  `Event::Silenced`, which shows "Silenced" combat text and writes a
  combat log line. It also breaks a cast that is not exempt.
- `World::switch_modal` runs when a modal ability is used. It takes off
  the effects the user put on with the other members of the group. If
  the same ability's effects are already on the same unit, it takes them
  off instead. That use then puts nothing on and starts no cast bar.
- Movement and jumps do not break a cast or channel of an ability with
  `ablCanCastWhileMoving`.
- Alt+F swaps the focus target and the primary target. The input mapper
  now reads Ctrl and Alt chords on keys. A chord falls back to the key's
  own binding when the chord is unbound.

### What was inferred

- A silence breaks a cast under way, as a stun does.
- A jump does not break a cast that goes on while moving.
- Using a modal toggle that has a cast bar a second time takes it off at
  once, with no cast.
- A silence does not fill Resolve, and Resolve immunity does not stop
  it. None of the data checked says either way.

### Known gaps left by WP-2.5

- The ability bar still shows silenced, stunned and grounded-only
  abilities as ready.
- Talents that grant casting while moving to an ability are not read.
- The player's airborne flag lags the movement by one step.
- Pacify and disarm effects were not found, so `AC-M04` stays in
  progress.
- In the trace, Guard's own aura on the guardian did not go on. That
  aura needs a tag on its user, and the test character lacked the tag.
  This predates WP-2.5 and belongs to WP-2.9.
- Toggling a modal ability off still spends its cost and starts the
  global cooldown.

### How it was checked

- New `sim` tests cover a channel that goes on while its user moves and
  jumps, silence against a flagged and an unflagged ability, a grounded
  ability in the air, a modal group of two toggles, and a modal toggle
  with a cast bar. New `input` tests cover Alt+F, a held modifier with
  an unbound chord, and F2.
- A trace built real class kits from the install and ran them in the
  sim. The six move-cast channels kept going over 3.6 meters of
  movement. Force Barrier passed the check while silenced, and the other
  abilities were refused. Stealth went on with one use and off with the
  next. The six grounded-caster abilities in the kits were refused in
  the air: Mad Dash, Blade Blitz, Exfiltrate, Scamper, Hightail It and
  Covered Escape.
- The unit tests for `sim`, `input`, `swtor_world`, `openhero` and
  `viewer_bodies` pass. One live data test in the outfit catalog fails on
  a lightsaber's tuning effect. This work does not touch that code.
- It has not been run in the game yet.

## WP-2.7: stealth and cover (in progress)

### What the game does

- `ablBreaksStealth` is set on 533 of the 1,710 class ability records.
  It covers heals such as Kolto Probe and Diagnostic Scan, and attacks
  such as Maul, Shiv, Snipe and Force Lightning. Sleep Dart, Mind Trap,
  Mind Maze, Infiltrate and the vanishes lack it. Backstab and Eviscerate
  also lack it, though both do damage.
- Stealth level is stat 49 and detection level is stat 50. Each class
  stealth gives 15 stealth levels. Force Cloak, Force Camouflage,
  Disappearing Act and Cloaking Screen give 100 for 10 seconds. Talents
  give 2 to 10 more. Detection talents give 1 to 5.
- The global combat values hold the detection constants. A looker starts
  at 100. Its score falls by 6.25 a metre when the stealthed unit is in
  front, by 20 a metre to the side and by 25 a metre behind. Each level
  of difference, each stealth level and each detection level is worth 5.
  Weak enemies lose 15, and strong enemies, bosses and players gain 15.
  Within 1 metre the score gains 500. An enemy notices at 50, a
  suspicious enemy at 25 and a player at 25. Checks run every 0.2 to 0.5
  seconds.
- The cover effect is `abl.state.take_cover`. It gives a player +20%
  ranged defense only with the Hold Position talent of the Agent or the
  Smuggler. Deployed Shields or Riot Screen give 5% less damage taken in
  cover. Sniper's Nest or Foxhole raise energy regeneration. A talent's
  effect gives full pushback resistance, and Hold Your Ground calls an
  immunity named Unshakable. Enemies get a 20% cover defense stat
  instead.
- `effIgnoresCover` is set on 4 records, and all of them are
  environment hazards.
- The client scripts only read stealth and cover to show them. The rules
  run on the server.

### What OpenHero does now

- An ability ends its user's stealth when it carries the flag or does
  damage. Leaving stealth takes off the auras that came with stealth.
- `sim::stealth` scores detection from the constants above, using the
  looker's facing, its rank, both units' levels and their stealth and
  detection levels. The AI uses it in place of the old rule, which saw a
  stealthed unit within half the aggro radius.
- Enemies face where they walk and what they fight. Spawned enemies face
  the way their spawner points, by the same rule the viewer uses to draw
  them. Units carry a level, and the player's follows `player_level`.
- A player kit builds a cover aura from the cover record, keeping only
  the parts the player's abilities and talents switch on. Taking cover
  puts it on, and leaving cover takes it off. Units without the aura
  keep the old flat +20% ranged defense and pushback immunity.
- Attacks whose effects ignore cover get no cover bonus against them, and
  they can leap to or pull a unit in cover.
- An enemy checks for stealthed foes once every 0.2 to 0.5 seconds. Each
  wait is worked out from the unit and the time, so a run repeats exactly.
  Foes out of stealth are still noticed at every step.
- An enemy whose detection score against a stealthed foe is at least 25
  but under 50 becomes suspicious of it. It stops, turns to watch the
  foe and reports one `Suspicious` event, which the combat log shows.
- An interrupt keeps the tags of the record that does the interrupting.
  Every class interrupt's lockout record carries the same interrupt tag,
  and an aura immune to that tag stops the interrupt. Polarity Shift is
  such an aura, and so is the cover effect's Unshakable, whose
  description reads "Cannot be interrupted.".
- An interrupt also keeps the tags its root record refuses on the
  target. Distraction, Quell, Force Kick, Mind Snap and Disruption refuse
  a target that carries an effect with the uninterruptible tag. Force
  Barrier, Polarity Shift and Unshakable carry that tag.
- A sub-effect's condition now holds back only that sub-effect's own
  actions. The aura builder puts a sub-effect's runtime condition on the
  whole aura only when the sub-effect is the record's own gate (it has no
  actions) or when the sub-effect adds something to the aura, such as a
  stat or a slow. Before this, the class stealths carried the condition of
  an on-apply sub-effect that runs only after a vanish, so the sim never
  put the class stealth aura on, and its 15 stealth levels never applied.

### What was inferred

- How the detection constants combine into one score.
- That a damaging attack ends stealth even without the flag.
- That a unit of unknown level counts as the same level as the looker.
- What a suspicious enemy does. The game's data holds only the threshold.
- That an interrupt the target is immune to still uses up the ability.
  Only the interrupt does nothing.

### Known gaps left by WP-2.7

- A gated sub-effect that sets a field of the aura to the value an
  earlier sub-effect already gave it counts as adding nothing, so its
  condition is dropped. None of the three records read one by one does
  this, but the other 116 changed auras were not read record by record.
- Detection and suspicion beyond the aggro radius are not searched.
- The suspicion has no mark over the enemy's head yet. Only the combat
  log shows it.
- Nothing in the player ability, talent or state records puts Unshakable
  or the full pushback resistance on a unit in cover. The cover effect
  gives the pushback resistance only while its wearer has an effect with
  a certain tag, and no player record carries that tag. Leaving cover
  removes Unshakable by its tag, so the game puts it on while the unit is
  in cover, from the server. OpenHero honours Unshakable's immunity once
  something applies it, but nothing applies it yet.
- Directional cover is not in the data. The sim has modelled it by inference
  since 22 December.
- Force Barrier's state lasts only while its channel runs, and it heals
  on each tick. The aura builder does not make an aura from such a
  record, so Force Barrier does not make its user uninterruptible in
  OpenHero.
- `AE-M06` was open when this was written, and the 29 December section above
  has its present state. Each area places cover points as room instances of
  the cover point asset. Each holds a position, a scale, a facing and
  other properties whose names are hashed with an unknown function. The
  search for a nearby point, the roll range and the cover rules run on
  the server. World cover points, rolling to cover and the cover
  animations were not started then.
- The plan's test `cover_blocks_interrupt_unless_ignores_cover` is not
  written, because the data shows no interrupt immunity in cover itself.
  Unshakable is a separate effect.

### How it was checked

- New `sim` tests cover the breaks-stealth rule, detection range in front,
  to the side and behind, stealth levels, ranks, levels and detection
  levels, stealth auras coming off, and an enemy that notices a
  stealthed player only at 1 metre.
- A trace built real class kits from the install. Snipers and
  Gunslingers got +20% ranged defense from cover, and the Operative,
  Scoundrel, Assassin, Shadow, Marauder and Commando got none. The
  vanishes gave 100 stealth levels, which hide the player beyond 1 metre.
  The class stealths gave 0 or 2, which is the known gap above.
- The unit tests for `sim`, `input`, `fmt_swtor`, `swtor_world`,
  `openhero`, `play` and `viewer_bodies` pass.
- It has not been run in the game yet.

### The sub-effect gate fix (2026-12-18)

- The `--def` mode of `combat_flags_probe` now prints each aura's stealth,
  speed, stats, runtime conditions and rank conditions.
- The Sorcerer, Sage, Scoundrel and Operative class stealths now build an
  aura with stealth, 85% movement speed and 15 stealth levels. Its only
  runtime condition is that the wearer is a player.
- The new `--stealth` mode of `combat_flags_probe` uses each stealth
  ability in a running sim and uses it again 3 seconds later. Each of the
  four class stealths hid the player with 15 stealth levels and 85%
  movement speed, and the second use ended stealth and took the levels
  away. Force Cloak, Disappearing Act and Cloaking Screen gave 100 stealth
  levels, and their cooldown refused the second use. A normal enemy of the
  same level noticed the player only within 1 metre with either 15 or 100
  stealth levels, because the inferred detection score stays below 50
  beyond that.
- All 2,672 player abilities were built before and after the change. 119
  auras lost runtime conditions, and nothing else about any aura changed.
  The conditions removed were: 64 "the wearer is alive", 18 "the caster
  lacks a tag", 17 "the caster has a tag", 16 "the wearer lacks a tag",
  13 "the caster is alive", 10 "the caster is dual wielding", 8 "the
  caster is a player", 6 "the wearer has a tag", 4 "within 7 m", 4 "the
  wearer is not the primary target", 3 "the wearer is a player", 2 "the
  wearer is not a player", 2 "the strike hit", 2 "the wearer is dead",
  2 "the caster is not dual wielding", 2 "within 4 m", 2 "within 30 m"
  (range type 2), 1 "within 30 m" (range type 1), 1 "the caster is in
  combat" and 1 "within 40 m". Many were copies of a condition the aura
  kept, or pairs such as "is a player" and "is not a player" that no unit
  could pass together. Electro Net's slow carried such a pair, so it
  never went on before.
- `effect_tree` looked for the Agent's abilities under
  `abl.imperial_agent.`, but the install names them `abl.agent.`. It now
  lists both, and the census above includes the Agent's 206 abilities.
- Electro Net, Leg Slash and Cyclone Slash were read record by record.
  Their dropped conditions sat on sub-effects whose actions are calls,
  removal-time strikes or the strike's own weapon damage, which the aura
  does not hold.

## WP-2.8: Resolve and knockdowns (implemented)

### What the game does

- A knockback action names a momentum, a pitch in degrees above the
  ground, a yaw, a center and a knockdown rule. The knockdown rule is
  never, immediately, possibly or eventually.
- The server works out a throw's path and sends the client only its
  waypoints. The client's own gravity for a body in free fall is 25 m/s².
- Many knockbacks sit in records that act at once, with no duration.
  Force Wave and Overload throw their targets and then call a 3 second
  stun on weak and standard enemies only. The rank check sits on the
  sub-effect that makes the call.
- Roots and the slows that replace them name an `ImmuneByResolve` gate
  with a sign. The root goes on only while the target is not immune by
  Resolve, and the slow only while it is.
- Of the 313 player movement speed changes, 2 are marked additive. Both
  are Swiftness's 5%, on the Sentinel and Marauder trees.
- SWTOR has no player block key and no stagger.

### What OpenHero does now

- A knockback is a ballistic throw. Its distance is the launch speed
  squared times the sine of twice the pitch, over the gravity. Its flight
  time is twice the launch speed times the sine of the pitch, over the
  gravity. Force Push throws 12 m in 0.59 seconds. Fragmentation
  Grenade, Missile Blast, Thermal Grenade and Explosive Round throw 3.6 m
  in 0.78 seconds. Force Wave and Overload throw 6.5 m in 0.55 seconds.
- A knockback in a record that acts at once becomes a hidden aura that
  lasts one step on each target hit. Rank, Resolve, cover and immunity
  rules apply to it as to any aura. Force Wave, Overload, Cover Pulse,
  Pulse Detonator, Quick Shot and Overload Shot threw no one before.
- A rank check on a sub-effect that calls a record now stays with that
  record. Force Wave's knockdown stun no longer lands on strong enemies.
- An immediate knockdown lasts the throw's flight time plus the usual
  0.8 seconds to stand up.
- The `ImmuneByResolve` gate is read with its sign. Only stuns fill
  Resolve now: hard stuns at 200 points a second and mezzes at 100. A
  root fills none.
- The unit's separate slow and guard fields are gone. A slow or a
  defensive cooldown read without effect records goes on as an aura.
- Additive speed changes add to the strongest speed buff. The other speed
  buffs still compete, and the strongest slow applies after them.
- The action style's block and stagger stay as an option that is off by
  default. Since 29 December blocking has its own switch, `Rules::block`. In SWTOR's own combat the sim refuses to raise a block, so
  nothing can stagger. A block held when the player switches back to
  SWTOR's combat now comes down; before, it stayed up and refused every
  ability.

### What was inferred

- The launch speed for each point of momentum, 7.2 m/s. It is set so
  Force Push throws about 12 m, because the scale is not in the data.
- That an immediate knockdown lasts the flight plus the stand-up time.

### Known gaps left by WP-2.8

- Knockbacks reached only through a tick, a timer's end or an Else
  branch are not followed. They include Concussion Charge, Series of
  Shots, Backstab, Jet Boost, Orbital Strike, Mortar Volley, Deadly
  Onslaught, Death From Above and Explosive Dart.
- The center and the yaw of a throw are ignored. Every throw goes
  straight away from its caster.
- Force Push throws and knocks down strong enemies too, because its
  records carry no rank check. Whether the game does the same is not
  checked.

### How it was checked

- New `sim` tests cover a throw's own flight time, the Resolve gate's
  two signs, additive speed, the record-less slow and guard as auras, and
  lowering a block after the action style is switched off.
- New `swtor_world` tests cover the ballistic throw.
- `combat_flags_probe --trace` used Force Push, Force Wave, Overload,
  Quick Shot and Plasma Grenade from the install in a running sim,
  against a standard enemy and then a strong one. The numbers above come
  from those runs. Force Wave and Overload stunned the standard enemy and
  gave the strong one only the throw and the 5 second root. Neither
  enemy's Resolve bar was full, so the slow that replaces the root stayed
  off.
- `combat_flags_probe --census` built every player ability's auras before
  and after the change. The differences were 25 tick damage types, 6
  absorbs, 10 knockbacks, 8 newly built auras and the new throw auras,
  and nothing else.

## WP-2.9: auras and Guard (in progress)

### What the game does

- Guard's protection on the ward is a passive record that ticks every 3
  seconds. Its tick only checks the range to the guardian and switches
  looks and an icon. It redirects 50% of the damage from enemy players
  to the guardian, takes 5% off the ward's damage taken and 25% off its
  threat. The record's range check names 16 m and the tooltip says 15 m.
  The damage arc between the two plays only on a hit from a player.
- Every ticking damage action names its damage type. Of the player
  ticks, 31 are kinetic, 13 energy, 49 elemental and 35 internal.
- An absorb names a share of standard health, a fixed amount and a
  healing-power coefficient. Saber Ward's triggers name only Force and
  tech attacks. Force Armor, Ballistic Damper and the others name any
  attack.

### What OpenHero does now

- Guard's protection on the ward is built and goes on. The builder
  refused it before, because the record ticks. A ticking record is now
  allowed when nothing it ticks harms or heals.
- Guard splits only hits from enemy players. OpenHero has no PvP zones,
  so an enemy player is a hostile unit without an AI.
- An ability's looping looks hold while any aura it put on the holder
  lasts. Guard's looks on the ward and on the guardian stay up.
- Damage over time takes its record's damage type.
- An absorb counts its healing-power coefficient times the caster's bonus
  healing. Only absorbs whose every trigger names Force or tech attacks
  are limited to those attacks. Before, every absorb was limited to them.
- An over-time tick applies the caster's talents for its ability at each
  tick.
- The HUD's made-up "Defensive Guard" effect slot is gone, because a
  defensive cooldown now shows as its own aura.
- When the guardian is farther than the 15 m redirect range, Guard's buff
  slot on the ward shows the game's own out-of-range record
  (`abl.jedi_knight.guard/24/5`): the `guard_desat` icon and the
  description "Out of range.". The record is found from the records
  the ward's tick calls that have an icon and whose range check asks
  for more than 15 m. The game marks `/24/5` hidden in its data, as it
  does the look records, so a hidden record with an icon is allowed.
- Heal-over-time ticks roll the caster's critical chance and add its
  surge on a critical, as a direct heal does. The caster's auras for that
  attack type count. Ground-zone heal ticks use the same rule.
- A channel's own state record (record 1 of a channeling ability) is
  built as an aura that lasts while the wearer is activating the ability,
  not for a fixed time. Force Barrier's record is one: while the channel
  runs, the wearer is rooted, immune to all four damage types (its
  `GrantImmunity` actions cover Kinetic, Energy, Elemental and Internal),
  immune to the effect tags it names, and its immediate `Dispel` removes
  debuffs carrying those tags. The aura comes off the moment the channel
  ends, breaks or is cancelled.

### What was inferred

- That the game reads a tick's talents at each tick.
- That a tick with no damage type of its own is internal when it comes
  from a Force or tech ability.
- The 15 m Guard range, from the tooltip, against the record's 16 m.

### Known gaps left by WP-2.9

- Guard's two hidden look records (`/24/4` `guard_aura` and `/24/6`
  `guard_caster_aura`) are now cued by range. The new viewer code for
  that was not viewed, so the visuals are unverified.
- Force Barrier's per-tick 1% maximum-health heal and its Enduring
  Bastion charges on ticks 2, 4 and 6 are built. The live `--def` probe
  has no known abilities, so its sub-effect 4 (gated on `HasAbility`) is
  not built there; the sim test and the synthetic `swtor_world` test
  cover the tick path.
- OpenHero has no PvP flag, so a hostile unit without an AI stands in
  for an enemy player.

### How it was checked

- New `sim` and `swtor_world` tests cover Guard's aura, damage types,
  absorbs and per-tick talents.
- `combat_flags_probe --trace abl.jedi_knight.guard` put the guard on an
  ally. An enemy with an AI hit the ward for 10,000: the ward lost 9,500
  and the guardian lost nothing. An enemy player hit it for 10,000: each
  lost 4,750.
- The same trace showed Corrosive Dart ticking as internal, Plasma
  Grenade as elemental, and Force Armor's absorb taking any attack.
- `combat_flags_probe --def abl.jedi_consular.force_barrier` on the
  retail install shows one aura that is rooted, immune to damage, has
  its 35 immune tags, is bound to the channel, and lasts the 8 s
  channel. It still does not heal on ticks (see the gaps).
- `combat_flags_probe --def abl.jedi_knight.guard` shows the ward aura
  with its redirect and the out-of-range record
  `abl.jedi_knight.guard/24/5` (id `8318430974553261872`).
- The HUD's switch of Guard's icon and text was not viewed in the
  viewer.

## The probes

`crates/cli/examples/combat_flags_probe.rs` reads the combat flags from the
install. Run it with `OPENHERO_GAME_DIR` set to the install.

- `--channels` lists every player channel with its tick interval, whether
  its ticking sub-effects also fire on apply, its alacrity and pushback
  flags, and its tooltip tokens.
- `--pushback` counts the casts, channels and instants that set
  `ablUsesSpellPushback`.
- `--timers` lists the cooldown timers that more than one ability shares.
- `--kind <n>` lists every player effect record holding an action of
  that kind, with its parameters.
- `--def <ability>...` prints each built aura, with its ticks, absorbs,
  redirects, knockbacks and reactions.
- `--census` prints every player ability's auras in a stable form, for
  diffing two builds.
- `--trace <ability>...` uses real abilities in a running sim against a
  standard enemy and then a strong one, and prints the throws,
  knockdowns, stuns, auras, hits and Guard's split.
- `--interrupt <interrupt> <ward>...` has an enemy start a cast while
  wearing each ward ability's auras, then uses the real interrupt on it.

`effect_tree <out.txt> [prefix...]` writes ability effect records out
whole, and `cover_points <area id>` lists an area's cover points.

Run probes under `systemd-run --user --scope -p MemoryMax=8G`. A virtual
memory limit (`ulimit -v`) breaks opening the install, because its archive
maps count against the limit.

## What to pick up next

All of Phase 2 so far is merged into `main`, except the work on branch
`combat-p3/resources` in worktree `OpenHero-p3-resources`. That branch
holds the new WP-2.9 work and the first part of WP-3.1. The old
`combat-p2/*` worktrees are no longer needed.

### WP-2.7: stealth and cover

- Run the class stealth and a suspicious enemy in the game.
- Give a suspicious enemy its mark over the head.
- `AE-D11`: decide how to put Unshakable and the pushback resistance on
  a unit in cover, since no player record does it.
- `AE-M06`: done in code on 29 December. Test cover spots and the roll in the
  game.

### WP-2.8: Resolve and knockdowns

- Follow knockbacks reached through ticks, timers and Else branches.
- Read a throw's center and yaw.

### WP-2.9: auras and Guard

- `AC-M09`: play Guard's range look records (`/24/4` and `/24/6`) when
  the ward's distance from the guardian crosses the range.
- OpenHero has no PvP flag to tell an enemy player from a hostile NPC.

### WP-3.1: class resources (in progress)

Done in `combat-p3/resources`:

- `swtor_world::arsenal::Resource` is now `Focus`, `Rage`,
  `Force { max }` (600 for Sage and Sorcerer, 100 for Shadow and
  Assassin), `Energy`, `Heat` and `Cells`. Each of the 16 `CLASS_KITS`
  entries has its own.
- `Practice` takes three thresholds (`energy_steps`) and four rates
  (`energy_rates`, default 5, 3, 2 and 1 a second). `energy_pool` builds
  the four energy tiers; `heat_pool` builds an inverted 0..100 Heat pool
  that starts at 0, adds the cost of each ability, refuses a cost that
  would pass 100, and cools at the four rates in reverse (5 under 40
  heat, 3 from 40 to 59, 2 from 60 to 79, 1 from 80).
- `Pool` takes three steps and a base rate (four tiers), has an
  `inverted` flag for Heat, `can_spend`, and `advance_paced(now, pace)`
  that scales the rate by the unit's Alacrity pace. `World::step` calls
  it with `Unit.pace`, and `check_ready` uses `can_spend`.
- `arm_player` gives Focus and Rage a 0..12 pool that drains out of
  combat, Force a 600-point pool at 8 a second or a 100-point pool at
  10 a second (`[verify]` the 10), Energy and Cells the four-tier 100
  pool, and Heat the inverted cooling pool.
- `hud_bridge` sends the HUD's own `ENERGY_STYLE_*` code for each
  resource (Force 1, Focus 2, Rage 3, Energy 4, Heat 5, Cells 6) and
  shows the Trooper's pool as 12 cells.
- `AbilityDef.cost_slot` records which cost field the ability fills and
  the HUD's quickbar slots follow it (`ablEnergyCost`, `ablForceCost`,
  `ablActionPointCost`).

Also done in WP-3.1:

- `CR-D05`: the Trooper bar picks its ammo style by discipline: Plasma
  (6) for Plasmatech and Assault Specialist, Ion (7) for Shield
  Specialist, Armor-piercing (8) for Gunnery and Tactics (High Energy
  Cell uses the armor-piercing clip), and Normal (9) for Combat Medic
  and the default. The last three mappings are inferred from the cell
  names and clips.

Still open in WP-3.1:

- `AC-D14`: out-of-combat regen constants are still estimates, and
  Sprint is still a movement override, not an aura. The sprint record
  `abl.player.sprint/30/3` adds 35% movement speed (135%) when out of
  combat, with talent branches of 50, 65 and 80%; the builder cannot
  read its `IfElseBlock` gates yet.
- Trooper cell cost scale: costs use the ability's own energy cost field.
- Whether Alacrity should scale Heat cooling the same way is inferred
  from the audit note.

### WP-3.2: secondary class stacks (implemented)

- `sim::Unit.stacks` holds a `StackPool` per `StackKind`: Centering/Fury
  (0..30), Upper Hand/Tactical Advantage (0..3), Supercharge (0..10)
  and Energy Lode (0..4).
- `AbilityDef.stack_cost` makes `check_ready` return `Refusal::Stacks`
  and `use_ability` spend the stacks; `stack_gain` adds them when the
  ability is used.
- `arsenal::player_kit` sets the costs and gains: Focus/Rage spenders
  build Centering/Fury one per point, and Zen, Berserk, Transcendence,
  Predation, Inspiration and Bloodthirst need all 30; Blaster Whip and
  Backstab grant Upper Hand/Tactical Advantage and Sucker Punch and
  Laceration spend one; Supercharged Cell and Gas need 10 Supercharge;
  Cell Burst and Energy Burst spend one Energy Lode. Commando and
  Mercenary build Supercharge one per energy-cost ability, and Vanguard
  and Powertech build Energy Lode one per energy-cost strike. Those two
  build rates are inferred.
- The HUD has no secondary stack bar yet; the pools live in the sim.

### WP-3.3: discipline packages and tank stances (implemented)

- `CR-D08`: the tank stances already carry Threat +2000 from their
  records, and the sim's threat multiplier turns that into three times
  threat. Verified with `combat_flags_probe --def` on Combat Technique,
  Dark Charge, Ion Cell and Ion Gas Cylinder.
- `CR-D09`: `player_kit` loads the discipline's `_mods` package
  (`medicine_mods` for Operative Medic) and the advanced class's
  `utility` package. Choice selection is still WP-3.4, so every ability
  in those packages is loaded up to the player's level.
- `CR-D10`: `player_kit` fills the condition context with class id,
  advanced class id, discipline id, faction, level and known abilities.
- `CR-D19` is resolved: reward conditions get class, advanced class,
  discipline, faction, the player's level, worn and carried item record
  ids, and the record ids of the abilities and talents in the player's
  kit. Achievements stay empty because OpenHero has no achievement
  system.
- `CR-M06` is resolved. `talent_aura` maps all 23 `STAT_*` ids found in
  `tal.*` modifiers. The last seven are area radius (104, +1 m to a
  sphere's radius: +100 cm), conditional damage (220 below 30% target
  health, 221 against a target with the bleed tag, 250 against a target
  with the burn tag, 389 against a target with the accuracy-reduced tag)
  and lifesteal (391 adds its share, 392 multiplies it). `Damage` now
  carries `HealthStealPercentage`, and the sim heals the attacker for
  that share of damage dealt on hits and over-time ticks. The tag hashes
  are FNV-1a 64-bit of the upper-case tag name, checked against
  `tag.abl.debuff.trauma` in the records. A level 75 census of all 1823
  `apc.*` packages showed no unplayed modifiers.

## 20 December 2026: WP-3.4, WP-2.7 and WP-2.9 on main

All of this is uncommitted on `main`. `cargo test --release -p input`
(32 tests), `cargo test --release -p sim --lib` (184 tests) and
`cargo test --release -p swtor_world --lib` (579 tests, 11 ignored)
passed, as did the two new ignored install tests against SSD2.
`scripts/viewer-quick.sh` builds `openhero`. Nothing here was viewed in
the movie or tried in game.

### WP-3.4: Ability Tree and discipline names

- `CR-D12` is resolved. Shadow's tank discipline is named Kinetic
  Combat in `input::options::DISCIPLINES`. Its key stays `combat`,
  which matches the install's `dis.shadow.combat`.
- `CR-D20` is resolved with no code change. The installed records are
  named `dis.sage.*`, `dis.sorcerer.*`, `dis.shadow.*` and
  `dis.operative.*`, so the `dis.{key}.` lookup matches them. The Sage
  name `force_wizard` is for `class.pc.advanced.*` only.
- `CR-M05` is partly done. Each of the 8 utility unlock tiers has a
  chosen slot in `Gameplay.utilities: [u8; 8]`. The value 255
  (`UTILITY_DEFAULT`) is the game's default pick. The choices are
  saved in `gameplay.txt` as `utilities d,d,...` and reset when the
  loadout or discipline changes. `player_kit_with_utilities` keeps one
  ability or talent for each tier from the discipline's utility data,
  gated by the tier's level. `player_kit` keeps every utility when it
  is given no choices, for older callers. The armory cache key now
  includes the advanced class and the utility choices.
- The host now handles `cmdsSetDisciplineChoice`,
  `cmdCommitDisciplineUtilities`, `cmdResetDisciplineUtilities` and
  `cmdSendDisciplineUtilityInfo`. `cmdSelectDiscipline` and
  `cmdCommitDiscipline` look up the discipline by its record id, and
  `openhero_loadout` and `openhero_discipline` reset the choices. The
  host answers the getters with these keys,
  `name:<discipline record id>`: `getsDisciplineChoices` (5 values per
  choice: level, selected asset, choice 1..3), `getsDisciplineUtilityInfo`
  and `getsDisciplineProgressionTreeInfo` (2 values per entry: id,
  level), and `getsDisciplineTreeLevels`. The last getter's shape was
  inferred from `ui_hud.dis` and is the least certain. The answers are
  refreshed when the discipline window changes its discipline, its
  choices or the character's level. Verified in the install:
  `dis.assassin.darkness` has 8 tiers at levels 23, 27, 39, 43, 51,
  64, 68 and 73; each tier has three bits (the default is the first
  bit, `some(3)`), and the assets mix `abl.*` and `tal.*` passives.
- `CR-D11` stays open. The static lists in `input::options`
  (`LOADOUTS`, `DISCIPLINES`, `CLASS_KITS`) and
  `panel_data::build_discipline_entries` still stand. The new probe
  `crates/cli/examples/discipline_utility_probe.rs` lists a
  discipline's utility tiers from an install.
- Not done in `CR-M05`: `getsDisciplineAbandonCost`,
  `getsDisciplineModifyStatus`, `getsDisciplineWindowInfo`,
  `getsPlayerLoadoutDisciplineUtilities`, and the abandon commands.

### WP-2.7: cover immunity

- `AE-D11` is resolved by inference. `cover_aura` now adds pushback
  resistance 1000 and Unshakable: the tags `6782094336916327973` and
  `6180055464194443893`, and immunity to the interrupt lockout tag
  `1958973194241254685`. The install's `abl.state.take_cover` shows
  that the pushback call hangs on the server cover tag
  `986331398374585558`, and Unshakable is removed by its own tag when
  the player leaves cover. The test
  `cover_aura_grants_unshakable_and_pushback_resistance` checks the
  resulting aura. This was not checked in game.
- `AE-M06` stayed open on this date. Natural cover points and the roll came
  later, as the 29 December section above describes.

### WP-2.9: Force Barrier tick heal

- `AuraTick` has a new field, `max_health_share` (per mille of the
  wearer's maximum health). An `ACTION_HEAL` over-time heal reads it
  from the action's `AmountPercent`, so Force Barrier's sub-effect 4
  heals 1% of maximum health each second. A sim test,
  `a_tick_heals_a_share_of_maximum_health`, covers the tick.
- Still open in `AC-M09` and WP-2.9: the Guard look records (`/24/4`
  and `/24/6`), the tether visuals, and the Enduring Bastion charge
  schedule (+1 charge on OnTick TickNumber 2, 4 and 6, and the charge
  transfer on removal). Those need per-aura tick counters and a
  `TickNumber` reaction condition.

## 21 December 2026: WP-3.4 and WP-2.9 close-out on main

All of this is committed on `main`. `cargo test --release -p sim --lib`
(186 tests), `cargo test --release -p swtor_world --lib` (all tests
pass, 11 ignored), and the `openhero` flash tests for discipline and
panel data pass. `scripts/viewer-quick.sh` builds `openhero`. Nothing
here was viewed in the movie, the viewer or the game.

### WP-3.4: Ability Tree getters and part of CR-D11

- `CR-M05` is resolved. `getsDisciplineModifyStatus` answers
  `[2, "", 2, "", 2, ""]`, so all three changes are allowed and have no
  error text. `getsDisciplineAbandonCost` answers 0 credits, so the
  movie's `canAfford` check passes. `getsPlayerLoadoutDisciplineUtilities`
  answers the chosen utility's asset id and unlock level as flat pairs
  for the character's current discipline. `getsDisciplineWindowInfo`
  answers an empty list. The fallback entries for all eight discipline
  getters were removed from `crates/flash_hud/src/ext/gets_general.rs`.
- The zero-argument `cmdRequestAbandonDiscipline` and
  `cmdRequestAbandonDisciplineInTheField` commands are handled as
  no-ops. OpenHero has no second combat style to abandon. The argument
  shapes were traced in `ui_hud.dis`.
- `CR-D11` stays open. The Discipline panel entries
  (`panel_data::build_discipline_entries`) and `discipline::styles_of`
  now read the install's `ClassRoster`, including the story class key
  mapping (`jedi_consular` to `jedi_wizard`, `sith_inquisitor` to
  `sith_sorcerer`, `agent` to `spy`) and the advanced class mapping
  (`force_wizard` to `sage`). The panel waits until the roster has
  loaded. `input::options::LOADOUTS`, `input::options::DISCIPLINES` and
  `swtor_world::arsenal::CLASS_KITS` remain static, so WP-3.4 stays
  `in_progress`.

### WP-2.9: Guard look records and Enduring Bastion

- `AC-M09` is resolved in code, not viewed in the viewer. The aura
  builder records the hidden look records an aura calls when their gate
  has an in-range check: Guard's `/24/4` `guard_aura` for 0 to 16 m and
  `/24/6` `guard_caster_aura` for 16 to 75 m. The damage arc `/24/3`
  is excluded because its record is not hidden. A new `guard_looks`
  system watches auras with looks, compares the source-to-target distance
  with each look's range, and on a range change stops the previous look
  and cues the new one. `FxLookStops` and `FxAppearances::end_look_hold`
  stop the held look when it leaves range.
- Enduring Bastion is built. `EffectRecord` triggers now carry
  `TickNumber`, parsed from `P_TICK_NUMBER` (25). `Aura` counts its own
  ticks. An `On::Tick` reaction with `Check::TickNumber(n)` fires only on
  tick `n`; a tick number of 0 or none fires on every tick. `Check::Charges`
  now requires an exact charge count, because Force Barrier's `/48/1`
  sub-effects 8 to 11 gate Bastion levels 1 to 4 on charges 1 to 4.
  On-tick reactions that heal or deal damage are skipped in the reaction
  builder so the aura's built-in tick does not run twice.
- Real-data probe results: `--def abl.jedi_consular.force_barrier` shows
  seven reactions (three OnTick charge reactions on ticks 2, 4 and 6,
  and four OnRemoved charge transfers to Bastion level auras with
  absorbs of 1%, 2%, 3% and 4% of the barrier amount). The `tick` field
  is None in that probe because the probe has no known abilities and
  sub-effect 4 is gated on `HasAbility`. `--def abl.jedi_knight.guard`
  shows the two look records with ranges 0 to 1600 cm and 1600 to
  75000 cm, after the damage arc was filtered out by the hidden flag.
- New tests: `a_tick_reaction_builds_charges_on_named_ticks`,
  `if_charges_matches_its_exact_count`,
  `enduring_bastion_ticks_build_charges_and_grant_a_level_aura`, and
  the extended `guard_names_its_out_of_range_record`.

## Building from a worktree

- Give each worktree its own build folder. Copy main's
  `target-box/release` into the worktree, then touch the worktree's
  `crates/` sources, because the copied outputs can be newer than the
  worktree's edits and Cargo then skips them.
- Do not point a worktree at main's build folder. Library names carry the
  same hashes in every checkout, so builds from two checkouts overwrite
  each other's libraries, and each can link the other's code.
- The compiler crashed with segmentation faults several times on this
  machine during this work. Build with 4 jobs and a larger stack
  (`RUST_MIN_STACK=33554432`), and retry a crashed build.

## WP-3.5, WP-3.6, and Phase 4 (WP-4.1 through WP-4.6)

The combined branch `combat-p4/combined` merges four verified branches covering
Combat Styles and Loadouts (`WP-3.5`), Consumables and Tacticals (`WP-3.6`),
Enemy AI and Threat (`WP-4.1` through `WP-4.5`), and Loot, XP, and Simulated
Populations (`WP-4.6`).

### Inferences recorded across WP-3.5, WP-3.6, and WP-4.1 through WP-4.6

- **WP-3.5 (Combat Styles and Loadouts)**: Hangar loadout commands
  (`cmdCreateNewLoadout`, `cmdLoadLoadout`, `cmdSetReadyLoadout`,
  `cmdRequestRemoveReadyLoadout`, `cmdRequestSwapReadyLoadout`) belong to
  Galactic Starfighter and are handled as no-ops, while character combat
  loadouts use `cmdCreatePlayerLoadout`, `cmdCopyActivePlayerLoadout`,
  `cmdLoadPlayerLoadout`, and `cmdSetPlayerLoadoutName`.
  `LoadoutState::default().second_style_unlocked` defaults to `true` so players
  can select a second Combat Style within their origin Force or Tech kind.
  `cmdToggleCombatStylesIconsWindow` and single-argument
  `cmdSetPlayerLoadoutName` are no-ops.
- **WP-3.6 (Consumables, Relics, Tacticals, and Implants)**: `MedpacSpec::for_level`
  uses a quadratic level curve (`400 + 40 * level + 7 * level^2`) scaled by
  quality, adding a 15-second heal-over-time on quality 3 or higher or reusable
  medpacs. Representative Stim, Adrenal, Proc Relic (30% chance, 20-second
  internal cooldown, 6-second buff), Click Relic (20-second buff, 120-second
  shared cooldown), Tactical, and Legendary Implant packages are classified by
  item name, record, and quality when GOM effect records are absent. Tacticals
  use `EQUIP_SLOT_TACTICAL` (slot 15) in `inventory_ui`, `gets_item`, and
  `armory::sync_equipped_gear_auras`.
- **WP-4.1 (Aggro Radii, BAF, and Perception)**: `pkg.aggro.npc.exterior_no_baf`
  and `pkg.aggro.npc.interior_no_baf` set `friend_radius_metres` to `None`
  because the `_no_baf` suffix disables proximity bring-a-friend across
  independent spawners. Level-difference aggro scaling (`effective_aggro_cm`)
  uses plus or minus 5% per level difference clamped to `[25%, 150%]` with a
  100 cm minimum when positive, and facing-cone perception (`perception_aggro_cm`)
  uses 100% front, 75% flanks, and 50% rear with a 100 cm minimum. Direct
  threat or taunt pulls set `ready_at` to `now` without a proximity pull delay,
  and Strong or higher NPCs (`toughness >= 4`) default to a 400 ms proximity
  pull delay when no encounter override is present.
- **WP-4.2 (Threat Thresholds, Taunts, and Threat Drops)**:
  `apply_threat_change` applies self-targeted threat drops and wipes to all
  living AI enemies' threat tables, and targeted threat changes to the
  specific enemy's threat table. `PeriodicInstance::threat_multiplier` is
  captured from `threat_multiplier_of(by, def)` at application time (`100` for
  ground-zone or aura-spawned periodics).
- **WP-4.3 (NPC Ability Selection and Healing)**: `AIHealthThreshold` on
  offensive strike abilities (`!self_help`) evaluates against the target's
  health, while `self_help` abilities evaluate against the caster's health.
  Enemy healers scan living same-alignment allies within ability range
  (falling back to `reach`) below the ability threshold (or below 80% health
  when the threshold is 0). `step_toward_or_flank` tries plus or minus 45
  degree and 90 degree lateral steps when `World::sight` blocks a direct line.
  `DifficultyMode` adds `Story` (25% for Champion and Boss), `Veteran` (100%),
  and `Master` (150% Champion and Boss, 125% others).
- **WP-4.4 (Evade, Anchors, and Reset Scrubbing)**: On Evade,
  `scrub_unit_combat_state` removes temporary auras (`duration < PERMANENT`) and
  all periodic instances targeting the unit while keeping permanent passives.
  Evading units resist incoming abilities (`Event::Resisted`) and skip target
  acquisition until within 100 cm of `pull_anchor.unwrap_or(home)`. Patrolling
  NPCs record `pull_anchor` on combat entry and preserve `home` until returning
  from Evade.
- **WP-4.5 (Encounter Waves, Event Spawners, and Hydra Triggers)**:
  `event_content_active` gates `is_event_content` spawners by case-insensitive
  substring match against `active_events` (or `"all"`), defaulting to empty in
  `spawners_in_room`. `hydra_runner` `"set attack wave"` updates
  `Brain::active_wave`, and `"reset encounter"` calls `reset_unit_for_respawn`
  and enqueues `"On Encounter Reset"`. `On Survive Combat` fires alongside
  `On Exit Combat` when a living enemy disengages, `On Damaged` fires on
  positive `Event::Hit` or `Event::Blocked`, and `On Arrive` and `On Depart`
  fire in `step_npc_patrols` when a Hydra script is attached.
- **WP-4.6 (Area Loot, Group Loot/XP, Corpse Despawn, and Pop Squads)**:
  Every body stays until its foe respawns (`WORLD_MOB_RESPAWN_MS` is `360_000`
  ms, 6 minutes; `CORPSE_ABANDONED_MS` was removed), dissolving over the last
  `CORPSE_FADE_MS` (`2_000` ms) via `corpse_fade` in `openhero_state`.
  `AREA_LOOT_RADIUS_M` is `20.0` m. `LOOT_ROLL_TIMEOUT_MS` is `60_000` ms (auto-pass on expiry), and
  `RollChoice` resolves `Need > Greed > Pass` with deterministic `1..=100`
  rolls. `GROUP_XP_RANGE_M` is `50.0` m, `group_xp_share` applies `+10%` per
  additional member (capped at `+30%`) split by level weight,
  `sim::progression::rested_after` accrues a full level (`level_needs`) in 4
  days in a rest area, capped at that level, and `apply_rested_xp` doubles kill XP up to
  the reserve. `CombatSquad` and `Quester` set `non_lethal_floor_pct = Some(50)`
  when `!sim::pop::can_kill(...)`, lifting when `engaged_by_player` is true or
  when `Quester` targets a non-quest-protected mob; `Quester` assists the
  player within 25 m.

## Phase 5 combat HUD, ragdoll physics, animation graphs, and combat audio

The branch `combat-p5/combined` implements `WP-5.1` through `WP-5.7`, resolving all 31 Phase 5 findings across combat HUD telemetry, Scaleform surfaces, defeat ragdoll simulation, runtime `.mph` animation blend trees, combat inverse kinematics, encounter music, live `.acb` combat barks, and Wwise RTPC and occlusion audio. Nothing in Phase 5 has been viewed in the live GUI viewer yet.

### Inferences recorded across WP-5.1 through WP-5.7

- **WP-5.1, WP-5.2, and WP-5.3 (Flash resource styles, quickslots, Resolve, focus, party, and refusal banners)**: NPC target `ENERGY_STYLE_*` codes are derived from `sim::Unit::resource` shape (`inverted` maps to Heat `5`, `max >= 30_000` maps to Force `1`, `0 < max <= 1_200` maps to Focus `2` or Rage `3`, and all other pools map to Energy `4`) because live NPC records are unmounted on `SSD2`. Secondary class stack pools (`Centering`, `UpperHand`, `Supercharge`, and `EnergyLode`) are surfaced as positive buff tray slots with live `quantity` counts alongside `Unit::secondary_stacks` and `Unit::secondary_max` because no dedicated secondary-bar AS2 invoke exists in `ui_hud.dis`. Ability refusal banners call the seven-argument `systemMessage` invoke with red RGB values `(255, 48, 48)` and English fallback text while `.stb` error string tables remain unmounted.
- **WP-5.4 (Flytext, combat log chat, death window gates, outfitter, and cursors)**: The disassembled HUD movies contain no AS2 `FlyText` MovieClip because SWTOR renders world-projected flytext on the engine side, so OpenHero upgrades that engine layer with extracted `swtor_fonts.gfx` glyphs, per-category `FlyText_*` toggles, per-channel lane anchoring, and outline alpha scaling. Medical Probe field-revive lockout escalation uses `[0 s, 120 s, 300 s, 600 s]` with a `900 s` decay window and Medcenter reset, and defaults `probe_charges` to `None` (unlimited subscriber revives) unless finite charges are configured. `WeaponClass::compatible_for_stamp` treats Lightsaber and Vibrosword as compatible, treats Double-Bladed Lightsaber, Electrostaff, and Techstaff as compatible, requires exact family matches for ranged weapons, and marks offhand Shield, Focus, Knife, and Scattergun items as invalid weapon-stamp targets (`4.0`). Hardware cursor overrides map in-range ground AoE placement to cursor `235`, out-of-range ground AoE placement to `232`, valid ability drag targets to `213`, and invalid drag targets to `221`.
- **WP-5.5 (Defeat ragdoll physics)**: `Muscles::death_schedule` fades hold from `0.55` to `0.0` over `0.0..0.18 s` and fades joint tone from `0.45` to `0.0` over `0.0..0.35 s` before settling into `Muscles::LIMP`. Default fatal-strike impulses use `[0, 25, -90]` N-s when knocked onto the back and `[0, 20, 75]` N-s when falling forward, clamped to `600` N-s.
- **WP-5.6 (Runtime `.mph` blend trees and combat IK)**: `.mph` `Additive` blend-tree layers read `HitFlinch` or `AdditiveWeight` (defaulting to `1.0`) to gate additive hit flinches, and `speed_scale` reads `MoveSpeed`, `Speed`, `LocomotionSpeed`, or `PlaybackSpeed` clamped to `[0.5, 2.0]`. Combat IK clamps head look-at to plus or minus `55` degrees yaw and `25` degrees pitch (zeroed beyond `105` degrees behind), clamps ranged torso aim pitch to plus or minus `28` degrees, clamps foot vertical offsets to plus or minus `0.25 m`, and clamps slope tilt to plus or minus `25` degrees pitch and `20` degrees roll. Procedural combat facial expressions (`Focused`, `Effort`, `Snarl`, `Pain`) apply jaw and brow rotations only while dialogue FaceFX lip-sync is inactive, and `hit_flinch` decays at `2.5 / s`.
- **WP-5.7 (Encounter music, `.acb` barks, and Wwise RTPC and occlusion)**: Combat music exit hysteresis waits `1.5 s` before transitioning from `CombatIntro` or `CombatMain` to `CombatSuccess` or `Ambient` so brief target drops do not restart combat stems, and an encounter with no explicit combat main cue picks at random from a pool: the numbered cues of the first family the bank holds (`action.mediumintensity.general_NN`, or `action.highintensity.boss_NN` for a boss), never the same track twice in a row when there is another. SWTOR's own rule for choosing is not known. `.acb` bark classification matches `.wem` entry names against category keywords (`aggro`, `low_health`, `crit`, `defeat`, `taunt`, `attack`, `pain`, `victory`) with a `2.2 s` per-actor cooldown for non-defeat barks and falls back to Wwise grunt events when no `.acb` voice bundle exists. Audio occlusion traces `Collision::segment_blocked` from the camera to the emitter (`y + 1.1 m`) and applies obstruction `0.55..0.85` scaling linear gain to `0.22..0.60` with low-pass cutoff metadata `850..20000 Hz`. Surface-material footstep switches modulate stone footstep banks with per-surface gain and pitch multipliers until per-material Wwise switch banks are verified on mounted `.tor` archives.
