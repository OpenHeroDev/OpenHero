# Handoff: combat parity, Phase 2

This note records where the combat parity work stood on 17 December 2026,
after WP-2.5, WP-2.6 and part of WP-2.7 were merged into `main`.
The plan itself is `docs/combat-parity-plan/plan.json`, and its progress
section is `docs/combat-parity-plan/README.md`. This note says what the
last session did, what it inferred, and what the next session should pick
up.

## Where the plan stands

- All seven Phase 1 work packages, WP-1.1 through WP-1.7, are
  implemented.
- In Phase 2, WP-2.1 through WP-2.6 are implemented. WP-2.7, WP-2.8 and
  WP-2.9 are in progress.
- No work package is verified yet. A package is verified only after it
  has been compared with combat in the live game.
- Of the 229 in-scope findings, 59 are resolved, 15 are in progress, 118
  are open and 37 are blocked on the retail install.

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

### Known gaps left by WP-2.7

- A gated sub-effect that sets a field of the aura to the value an
  earlier sub-effect already gave it counts as adding nothing, so its
  condition is dropped. None of the three records read one by one does
  this, but the other 116 changed auras were not read record by record.
- Detection checks run every AI step, not every 0.2 to 0.5 seconds, and
  there are no suspicion stages. Detection beyond the aggro radius is not
  searched.
- The talent parts of cover are left out: pushback resistance and the
  Unshakable immunity come through effect conditions the kit does not
  judge. Directional cover and interrupt immunity are not modelled.
- `AE-M06` is open: world cover points, rolling to cover and the cover
  animations are not started.
- The plan's test `cover_blocks_interrupt_unless_ignores_cover` is not
  written, because the data shows no interrupt immunity in cover itself.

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

## The probes

`crates/cli/examples/combat_flags_probe.rs` reads the combat flags from the
install. Run it with `OPENHERO_GAME_DIR` set to the install.

- `--channels` lists every player channel with its tick interval, whether
  its ticking sub-effects also fire on apply, its alacrity and pushback
  flags, and its tooltip tokens.
- `--pushback` counts the casts, channels and instants that set
  `ablUsesSpellPushback`.
- `--timers` lists the cooldown timers that more than one ability shares.

Run probes under `systemd-run --user --scope -p MemoryMax=8G`. A virtual
memory limit (`ulimit -v`) breaks opening the install, because its archive
maps count against the limit.

## What to pick up next

All of Phase 2 so far is merged into `main`. Work on from `main`; the
`combat-p2/*` worktrees are no longer needed.

### WP-2.7: stealth and cover

- Run the class stealth in the game, now that its 15 stealth levels apply.
- `AE-M07`: the detection check interval and suspicion stages.
- `AE-D11`: the talent parts of cover, directional cover.
- `AE-M06`: world cover points and rolling to cover. The `cover_points`
  probe lists the cover points an area places and their properties. Run
  it with an area id.

### WP-2.8: Resolve and knockdowns (worktree `OpenHero-p2-auras`)

- `AC-D08` is in progress. The knockback distance is still an estimate of
  4 meters for each point of momentum.
- `AC-D09` is open. The old slow and stun fields still exist beside the
  aura system.
- `AC-D15` is open. The optional action-style block and stagger rules
  have not been reviewed.

### WP-2.9: auras and Guard (worktree `OpenHero-p2-auras`)

- `AC-D04` is in progress. Guard's damage split does not tell PvE from
  PvP.
- `AC-M09` is in progress. Guard has no tether line between the guard and
  the ward.
- `AC-D06`, `AC-D07` and `AC-M10` are open. Damage over time still guesses
  its damage type, absorb shields still estimate their size, and effects
  over time do not follow the caster's stat changes.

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
