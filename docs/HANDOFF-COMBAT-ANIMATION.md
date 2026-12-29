# Handoff: combat reaction animations

> This is a record from 18 December 2026, not the current state. `swtor_world::actions` is now `swtor_combat_data::actions`, and the live tests are now in `viewer_combat`. The "Random basic attack swings" option is now called Random Flurry Order. Current docs: [Morpheme network graphs](MORPHEME-NETWORK-GRAPH.md), [How combat and movement work](GAMEPLAY.md) and [Status](STATUS.md).

This note records the rewrite of combat reaction animations, done on `main`
on 18 December 2026. It covers defences, damage overlays, saber locks and
the fight's attack results. The network graph layout and the checks run
against the install are in `docs/MORPHEME-NETWORK-GRAPH.md`.

## What changed

### Reactions come from the attacker's appearance script

The client plays no defence or hurt reaction of its own. The attacker's
appearance script asks the target for an action, such as `Parry`, `Dodge`
or `OverlayDamage`, and gates it on the combat result. OpenHero now does
the same.

- The script runner turns each target action into a reaction for the
  target's body. An overlay that the script plays on the caster goes to
  the caster, facing the target.
- The body resolves the action through its own action table and animation
  networks. It sets its weapon, the combat stance, standing, awake or
  stunned, the attacker's quadrant and the impact direction.
- An action whose provider is the overlay group plays as an overlay on top
  of every other layer. A locked action, such as a saber lock's loop or
  end, replaces what the body is doing. Any other reaction plays on the
  upper body and gives way to the body's own ability.
- OpenHero's own Defend, Block and Hurt reactions are removed, together
  with the defence sounds, the saber clash sound and the ricochet bolt they
  played. Those effects now come only from the appearance scripts.

### Network graphs pick the clip

An action that names a network state, such as `Attack|Normal|Action|Parry`,
is resolved by walking the network's graph with the body's inputs.

- The old clip-name matching is removed. That covers `network_action_clips`,
  the hand-written table `data/combat/action_clips.txt` and the old
  `resolve_network_clips`.
- The new walker lives in `fmt_swtor::mph_graph`. The resolver is
  `swtor_world::actions::resolve_action`.
- Caster abilities whose action names a network state also use the walker,
  after the action table's own clip choices and before the stock attack
  fallback.

### Quadrant and impact direction

The body computes the attacker's quadrant (`N`, `E`, `S` or `W`) and the
impact direction from the attacker's position. An attacker within 45
degrees of the body's facing is in front (`N`). An attacker more than 135
degrees away is behind (`S`). The impact direction is 180 or -180 for a
blow from the front, 0 from behind, -90 from the right and 90 from the left.

### Saber locks

Random saber locks are removed. That covers the saber lock module, its
three tuning values (`saberlock_chance`, `saberlock_cooldown` and
`saberlock_duration`) and its sounds. A body plays a `ParryLock…` action
only when a script asks for one, and the `SaberLockDisposition` control
parameter picks the clip. In the shipped game only a test ability's
scripts ask for one.

### Attack results

The fight now reports how an attack that did not land was turned aside.

- An attack whose accuracy fell short is a miss (result 30).
- A defender without a melee weapon dodges (result 62).
- A melee attack against a melee weapon is a parry (result 31).
- A ranged attack against a lightsaber is a deflect (result 53).
- Any other avoided attack is a dodge (result 62).
- A hit that a shield absorbed part of reports a glancing hit (result 63).

Each character carries its blade kind (none, melee or lightsaber), taken
from its weapon meshes or its class. The combat log and the floating combat
text show the new results.

### Flurry blows

A basic attack such as Strike lands its damage as several blows, and each
blow plays its own swing.

- A damage action names its blow count with `effParam_FlurryBlowsMin` and
  `effParam_FlurryBlowsMax` (ints 155 and 156). A missing count is one blow.
- Strike, Assault and both Saber Strikes open with a one-blow damaging
  reaction (a script whose name ends in `_reaction`). A two-blow swing in
  the next sub-effect follows it. That makes three blows in all.
- Other abilities land the blows of one damage row. Hammer Shot and Rapid
  Shots land seven blows, and NPC flurries land two or three.
- The fight lands the opening as the first hit. Each blow of the swing
  follows as its own strike, with its own to-hit roll and an equal share of
  the swing's damage. For Strike at level 75 that is 153 damage, then 155
  and 155. A flurry with no opening shares its one roll among all its
  blows.
- The body replays the ability's action for each blow after the first. It
  sets the network input `ChainCounter` to the blow's number, so
  `Knight|SlashChain` and the matching states of the other classes play
  their first, second and third swing.
- An action whose clip does not change with `ChainCounter` plays only its
  one clip, because a gun's burst shows every shot in that clip.
- The blows are 320 ms apart for three blows and 150 ms apart for seven
  blows. The gap is 900 ms divided by the blows after the first, held
  between 140 and 320 ms.
- The option "Random basic attack swings" plays the swings in a random
  order. It is off by default, because the game plays them in order.

### Fixes after the first test in play

The first test in play showed three faults. The player played no parry or
hit reaction. Enemies with two lightsabers swung with one hand, away from
the player. The player's gun, Force and saber-throw abilities aimed 30 to
60 degrees away from the target.

- A body's own network actions, such as the NPC flurry's `Attack` and a
  gun's `RangeShoot`, now set `EnemyQuadrant` from where the body's target
  stands. Before, the input was left out, and the networks' default (`S`)
  played `cb_2saber_attack_south_right`, a one-handed swing behind the
  attacker. A body facing its target now plays the forward swings
  (`cb_2saber_attack_right_1` and on).
- The same actions set `AttackStroke`, which alternates `Odd` and `Even`
  from one swing to the next. A body with two weapons also sets
  `WeaponSlot`. It swings with its main hand for two swings and its off
  hand for the next two. Four NPC swings with two lightsabers now play
  `right_1`, `right_2`, `right_7` and `right_6`.
- The network walk now goes to an additive blend's layer when the layer
  leads to a clip. Every gun fire state lays the standing shot
  (`cb_pistol_fire_1`) over the shot made on the move
  (`mv_cb_pistol_fire_1`). The walk used to take the move shot. The old
  stock attack played the standing shot.
- A target action that the attacker's script plays as an overlay, such as
  `Parry`, `Deflect`, `Dodge` or `Glance`, now plays on the overlay slot,
  on top of the body's own swing. Before, it went to the upper body and was
  dropped whenever the body was busy with its own ability, which is always
  the case for a player who keeps attacking. A locked overlay
  (`KillBlowDamage`) still replaces what the body is doing.
- The `swtor_world` example `action_walk_probe` walks one action through
  the table and its network, and prints each node, the inputs it read, and
  the additive blends of the network.

- The appearance script runner now fills in the target's weapons
  (`Context::target_weapons`). Each body reports its weapon every frame
  (`driven::set_body_weapon`), and the runner reads the target's slots
  with `driven::body_weapon_slots`. Before, the list was always empty, so
  every check on the target's weapon failed.
- `tor plays` now prints each script step's conditions and the script's
  random rolls.

### What the first log showed

The user ran the viewer with `OPENHERO_DRIVER_LOG=1 OPENHERO_FX_LOG=1` after
the fixes above, except the target weapon fix, and fought a two-lightsaber
Jedi Knight NPC.

- The NPC's swings were all forward swings with both hands:
  `cb_2saber_attack_right_1` to `_8`. No swing played a `south`, `east`
  or `west` clip.
- The player received 43 damage overlays (`ad_dg_saber_1h_north`) and 2
  critical damage overlays from the NPC's hits. The player's hit reaction
  therefore plays now.
- All 54 of the NPC's swings landed, so the fight rolled no parry against
  the player in that session. The parry routing is still unconfirmed in
  play.
- The NPC dodged six times. Each dodge came from the player's own Strike
  opening script (`epp.flurry.melee.jedi_knight.strike_anticipated`), not
  from a defended attack. That script rolls a variable named `reaction`.
  Step 1 rolls miss or dodge. Step 2 rolls again among miss, dodge, parry
  and glance, but only when the target holds a lightsaber, a polesaber or
  another melee weapon in its main melee slot. Steps 5 to 12 play the
  matching defence on the target at the start of the swing, whatever the
  hit's result. Because the target's weapons were never filled in, step 2
  never ran, and only miss and dodge could come up. The target weapon fix
  above addresses this. It was built but not yet tested in play.
- This opening defence is the game's own data. It plays before the fight's
  result is known, so a struck enemy can show a parry or a dodge.

## Inferences

These rules are OpenHero's own, because neither the game data nor the
client settles them.

1. A damage overlay (`OverlayDamage` or `OverlayCritDamage`) plays only on
   results 1, 32, 63 and 111. Many scripts play one with no result gate.
2. The avoidance rule above comes from a third-party server emulator, not
   from the shipped server.
3. A request action (`rq OverlayAction`) starts its walk at the second child
   of the network's first state machine.
4. The reaction inputs use the combat stance, standing and awake, and treat
   the character as out of cover and not ballistic.
5. The quadrant to the body's right is `E`, and an impact direction of -90
   is the right side. The node names agree with this.
6. The client turns the impact direction a further 90 degrees for one input
   whose name is not known. OpenHero leaves that turn out.
7. An overlay fades in and out over 0.1 seconds.
8. The CCS preview uses a lightsaber, the combat stance, standing and awake.
9. The server sets `ChainCounter` to each blow's number. The input is
   synchronized from the server, no client code sets it, and the retail
   game plays three different swings for Strike.
10. The gap between blows is the emulator's gap between follow-up hits.
    The game's own stat for it (`cbtFlurryBlowDelay`) has no known value.
11. The opening rule and the damage shares come from the emulator, not
    from the shipped server.
12. A blow count given as a range uses its largest value. The emulator
    picks a random count inside the range.
13. The order of strokes and hands is OpenHero's own. `AttackStroke` and
    `EnemyQuadrant` are synchronized inputs that the server sets, and
    `WeaponSlot` is a client input. Neither the game data nor the client
    code read so far says how they change from swing to swing.
14. A standing body shows an additive blend's layer when the layer holds a
    clip. The node type that sits in the layer over saber throws and some
    Force powers (`0x6d`) is not read, and the walk takes the base there.
15. An action the script plays as an overlay plays on the overlay slot,
    over the upper body, whatever its provider. The action table marks
    `Parry`, `Deflect`, `Dodge` and `Glance` as upper-body actions.
16. The weapon slot and type numbers OpenHero reports for each of its
    weapon kinds come from `weapon_slots` in the viewer and the
    appearance script reader. A two-lightsaber body has a lightsaber in
    slots 5 and 3, and a staff has a polesaber in slot 5.

## Checks run

After the fixes from the first test in play:

- `cargo test --release` passed for `fmt_swtor`, `viewer_bodies` (before
  the target weapon fix), `openhero` (214 passed) and `swtor_world` (574
  passed). The dye catalog test listed below still fails.
- The new `openhero` test
  `live_npc_swings_face_their_target_and_guns_fire_the_standing_shot`
  passes on the install. Four two-lightsaber swings resolve to
  `cb_2saber_attack_right_1`, `_2`, `_7` and `_6`. `RangeShoot` resolves
  to `cb_pistol_fire_1` and `cb_rifle_fire_1`, and `RangeFireRapid` to
  `cb_pistol_fire_3`.
- The target weapon fix was not built or tested when the session stopped.

Before those fixes:

- `cargo test --release -p sim -p fmt_swtor -p tuning`, and the unit tests
  of `swtor_world`, `viewer_bodies` and `openhero`, pass.
- One test outside this work fails. It is the dye catalog test
  `live_dye_matte_black_vulcan_black_and_look_sliders` in `swtor_world`,
  and this work does not touch its code. Whether it also fails on the
  previous commit was not checked.
- The two codex tests `async_codex_drops_stale_area_task_without_setting_last_area`
  and `async_codex_rapid_a_to_b_to_a_switch_handles_pending_and_cached_states`
  failed on one run and passed on the next, so they depend on timing.
- The `openhero` test `live_flurries_play_their_swings_in_order` finds 84
  abilities whose hit lands as a flurry. Six of them play a swing per blow:
  Strike, Assault, the Consular's and the Inquisitor's Saber Strike, and
  the NPC warrior and inquisitor stance flurries. It checks that Strike
  plays `cb_knight_saber_slash_1`, `_2` and `_3` in order, and that the
  fight lands Strike and Assault as three hits and Hammer Shot as seven.
- The `openhero` test `live_reactions_resolve_through_the_networks` traces
  five real abilities from the install through the script runner, the
  routing and the network walk.
- The ignored test `census_reaction_walks` resolved all 434 target actions
  for eight weapons and four sides. No walk stopped at an unread node.

## Legacy code that was not re-audited

- The stock attack fallback for network actions (`network_attack`).
- The arena role choice (`arena_role`).
- The random attack variants (`vary` and `variant_family`).
- `Request::Stagger`, which still plays the old hurt clips.
- The swing-timing wait (`Wait::Meet`) and the held-hit timing in
  `held_hits.rs`, which now delay only the draw and the knockdown.
- The creature body path.

## Known gaps

- Only the first target of a use gets the script's target actions. The other
  targets of an area attack play no reaction.
- Overlay clips report no clip notes to the target's scripts.
- A reaction plays at once when its script step fires.
- The fixes above have not been checked on screen yet. The log confirms
  the NPC's forward two-handed swings and the player's damage overlays.
  It does not yet confirm a parry on the player, a parry or glance from
  Strike's opening roll, or the aim of the player's gun abilities.
- The caster's own weapon slots still come from the class kit
  (`armory::weapon_of`), not from the body. A Jedi Knight with two
  lightsabers may report one lightsaber to its own scripts.

## Next steps

1. Run the viewer with `OPENHERO_DRIVER_LOG=1 OPENHERO_FX_LOG=1` and fight
   the two-lightsaber NPC. Check for `react: #… plays Parry` and
   `plays Glance` lines on the NPC from Strike's opening roll.
2. Let the NPC attack long enough for the fight to roll a parry against
   the player, and check that a `react: #1 plays Parry` line appears and
   the parry shows on screen over the player's own swing.
3. Use a gun ability and Saber Throw on a target, and check whether they
   still aim 30 to 60 degrees off. If Saber Throw does, decode node type
   `0x6d`.
4. Run `cargo test --release -p viewer_bodies`. The new test
   `a_bodys_reported_weapon_fills_the_scripts_target_weapon_checks` was
   written but not yet run when the session stopped.
- A saber throw and some Force powers lay node type `0x6d` over their clip.
  It may be the client's aim at the target. OpenHero does not read it, so
  if those abilities still aim away from the target, that node is the
  next place to look.
- An NPC's basic flurry (`abl.flurry.npc.melee` and the creature flurries)
  plays through the stock attack fallback, which starts no flurry. Those
  NPCs swing once for all their blows.
- All the blows' damage lands at the moment of the hit, as the emulator
  sends it. Only the swings are spread out.
- A share is a whole percentage, so seven blows deal 98% of the shot in
  all (14% each).
