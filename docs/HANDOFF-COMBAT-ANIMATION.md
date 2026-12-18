# Handoff: combat reaction animations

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

## Checks run

- `cargo test --release -p sim -p fmt_swtor -p tuning`, and the unit tests
  of `swtor_world`, `viewer_bodies` and `openhero`, pass.
- One test outside this work fails. It is the dye catalog test
  `live_dye_matte_black_vulcan_black_and_look_sliders` in `swtor_world`,
  and this work does not touch its code. Whether it also fails on the
  previous commit was not checked.
- The two codex tests `async_codex_drops_stale_area_task_without_setting_last_area`
  and `async_codex_rapid_a_to_b_to_a_switch_handles_pending_and_cached_states`
  failed on one run and passed on the next, so they depend on timing.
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
- The reactions have not been checked on screen yet.
