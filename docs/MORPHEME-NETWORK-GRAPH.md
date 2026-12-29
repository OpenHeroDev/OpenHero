# Animation network graphs and combat reactions

This document describes how an animation network (`.mph`) picks a clip for a
network state, and how OpenHero plays a combat reaction from it. It covers
only the file layout and the observable behaviour. It was decoded from the
install's own networks and checked against their node names.

## Where a combat reaction comes from

The client does not choose a defence or a hurt reaction itself. The
attacker's appearance script (`epp.…`) asks the target to play an action,
usually as an overlay, and a step condition on the combat result gates it.

- A census of all 21,032 appearance scripts found 619 that ask the target
  for a defence. `Dodge` appears in 351 of them, `Deflect` in 288, `Glance`
  in 205, `Parry` in 99 and `block` in 10.
- `OverlayDamage` appears in 1,100 scripts and `OverlayCritDamage` in 952.
  483 and 435 of them, respectively, have no result gate.
- The combat results the gates test are 1 (hit), 3 (resisted), 10 (immune),
  30 (miss), 31 (parry), 32 (critical hit), 53 (deflect), 62 (dodge) and 63
  (glancing hit).
- A paired saber lock is decided by the server. The only scripts that ask
  for `ParryLock…` actions belong to a test ability. OpenHero therefore
  starts no saber lock in normal combat. It plays a `ParryLock…` action only
  when a script asks for one.

## How OpenHero plays a reaction

1. The fight reports how each attack ended. A weapon attack that does not
   land is a miss when the attacker's accuracy fell short, a parry when a
   melee weapon met a melee attack, a deflection when a lightsaber met a
   ranged attack, and a dodge otherwise. A shielded hit counts as a glancing
   hit. These rules follow the server emulator and are inferred.
2. The result reaches the attacker's script runs before the attacker's blow
   lands, so the script's result gates see the real result.
3. When a step asks the target for an action, the target's body resolves it
   through its own action table and networks.
   - The action's first copy whose input conditions hold is used. `Parry`,
     `Block`, `Deflect` and `Glance` need a lightsaber, a pair of lightsabers
     or a double-bladed lightsaber, so a body with a gun plays none of them.
   - The action's provider names a group of networks. The first network of
     the group whose conditions hold plays it. The melee defences use the
     weapon's melee network, `Dodge` uses the weapon's dodge network, and the
     damage overlays use the overlay network.
   - The network's graph is walked from the action's state to one clip.
4. A damage overlay plays on top of every other layer. A defence plays on the
   upper body and gives way to the body's own ability.
5. OpenHero skips `OverlayDamage` and `OverlayCritDamage` when the result is
   not a hit, because many scripts play them with no gate (inferred).

## The inputs a reaction sets

- `Weapon`, `Stance` (`Combat`), `Posture` (`Posture_Upright`), `BrainState`
  (`Lucid`, or `Stunned` while stunned), `OverridePosture` (`None`) and
  `Ballistic` (`No`).
- `EnemyQuadrant`, from the attacker's bearing relative to the body's
  facing. Under 45 degrees either way is `N`. From 45 to 135 degrees is `E`
  on the right and `W` on the left. The rest is `S`.
- `ImpactDirection`, in degrees: 180 (or -180) for an attacker in front, 0
  behind, -90 on the right and 90 on the left. These are the values at which
  the overlay network places its forward, back, right and left clips.
- That `E` and -90 mean the right side is inferred from the clip names.
- `AttackStroke`, `AttackHeight` and `AttackStrokeHeight` keep the network's
  defaults (`Even`, `High` and `Mid`), because no action sets them (inferred).

## The graph in the file

The network definition is chunk kind 0. All numbers are little-endian.

- The chunk starts with 64-bit fields. The field at byte 8 is the node count.
  The field at byte 16 is the offset of a table of 64-bit node offsets. The
  field at byte 88 is the offset of the node-name table.
- The node-name table holds a 32-bit count and a 32-bit size, then three
  64-bit offsets from the table's start: the node ids (32-bit each), the name
  offsets (32-bit each) and the name bytes. One node can have several names.
  A state's full path, such as `Attack|Normal|Action|Parry`, is one of them.
- Each node starts with its type and its id as 32-bit words. Word numbers
  below count from the type word, which is word 0.

| Type | Node | Words read |
| --- | --- | --- |
| `0x14` | Control parameter | 2: default value (float). |
| `0x0a` | State machine | 2: default child index. 3: child count. 10, then every 8th word: child ids. |
| `0xc7` | Switch | 3 on: random weights (floats). 11: driving control parameter, or `0xffffffff` for random. 12: child count. 14, then every 2nd word: child ids. |
| `0xc6` | Switch without events | As `0xc7`, with the children from word 13. |
| `0x66` | Value blend | 6: driving node. 8: child count. 9 on: pairs of child id and value (float). |
| `0x6c` | Value switch | 3: driving node. 5: child count. 6 on: pairs of child id and value (float). |
| `0x68` | Clip | 2: index of the clip record in the clip chunk (kind 1). |
| `0x65` | Two-way blend | 2 and 3: the sources. 4: the weight node. |
| `0x6b` | Additive blend | 2: the layer. 3: the base. |
| `0x70` | Operator | 2: input node. 3: operation. 4 and 5: two constants (floats). |

- A control parameter named `input_X` holds the 1-based index of the value
  the action table lists for input `X`. `EnemyQuadrant` lists `N`, `E`, `S`
  and `W`, so `E` is 2.
- Operation 0 multiplies by the first constant, operation 2 divides by it,
  operation 3 subtracts it, and operation 10 clamps between the two
  constants. The rifle damage network's `div3` node halves `EnemyQuadrant`,
  so `N` and `E` share one branch and `S` and `W` the other, as the
  branches' names say.
- The clip record index points into the first rig group of the clip chunk.
  Each record's name id is at byte 80 of its 88-byte record.

## How the walk picks a clip

- A state machine goes to its default child.
- A switch driven by a control parameter goes to child `round(v) - 1`, held
  to the children it has. The overlay network's action switch confirms this
  rule: its seven children are in the order of `OverlayActionType`'s seven
  values.
- A random switch picks by its weights.
- A value blend goes to the child whose value is nearest the input.
- A two-way blend goes to its first source while the weight is under one
  half, and to its second source otherwise. Treating a blend as its stronger
  side is OpenHero's own simplification.
- An additive blend goes to its layer when the layer leads to a clip, and
  to its base otherwise. In the gun networks every fire state lays the
  standing shot (`cb_pistol_fire_1`, `cb_rifle_fire_1`) over the shot made
  on the move (`mv_cb_pistol_fire_1`, `mv_cb_rifle_fire_1`). The older
  stock attack played the standing shot. When the walk took the base,
  players saw gun abilities aim 30 to 60 degrees away from the target.
  That this was the cause is not yet confirmed on screen. Over a saber throw and some Force powers the layer
  is node type `0x6d`, which holds no clip and is not read. Which source a
  standing body shows is inferred.
- An action that sends a request instead of naming a state (the overlays'
  `OverlayAction`) starts from the top state machine's second state. The
  first state of the overlay network is empty (inferred).

## Checked results

These results come from walking the install's networks (`cli` example
`mph_graph_probe`).

- Saber `Parry`: `N` gives `cb_saber_parry_high_right_2` (or
  `cb_saber_parry_low_right_2` when `AttackHeight` is `Low`). `E`, `S` and `W`
  give `cb_saber_parry_east_right`, `cb_saber_parry_south_right` and
  `cb_saber_parry_west_right`.
- Saber `Deflect` and `Glance` follow the same sides with their own clips.
  `Block` uses `cb_saber_block_high_right_1` in front and the parry clips on
  the other sides.
- The double-bladed lightsaber and the unarmed networks have the same shape.
- `Dodge` on the saber dodge network gives `ev_dodge_right_2` for `N` and `E`,
  and `ev_dodge_right_3` for `S` and `W`.
- `OverlayDamage` with a lightsaber gives `ad_dg_saber_2h_north`, `_east`,
  `_south` and `_west` for directions 180, -90, 0 and 90.
  `OverlayCritDamage` gives the `_crit_damage_` copies.
- `ParryLockLoopEven` with `SaberLockDisposition` 0.0, 0.5 and 1.0 gives
  `cb_saber_lock_loop_b3_right_2`, `cb_saber_lock_loop_right_2` and
  `cb_saber_lock_loop_a3_right_2`.

- The rifle damage network halves `EnemyQuadrant` with a divide operator,
  then switches on cover. `Damage` gives `dg_right_2` or `dg_right_1` by side
  when the character is out of cover.

### Whole-table check

Every target action the appearance scripts ask for (434 names) was resolved
for eight weapons (unarmed, lightsaber, two lightsabers, double-bladed
lightsaber, pistol, two pistols, rifle and assault cannon) and four sides,
which makes 15,888 walks.

- 11,944 walks gave a clip.
- 1,344 found no copy of the action whose conditions hold. These are
  defences on ranged weapons, which the table gives only to melee weapons,
  and stun and get-up actions, which need a stunned or downed character.
- 268 named a state that the chosen network does not have. Examples are a
  saber lock on a pistol network and `Damage|HeadShotDamage` on the saber
  damage network. The client cannot play these either.
- 332 failed for another reason, mostly an action the table does not hold
  or a provider with no network for the weapon.
- No walk stopped at a node type the reader does not understand.

## Traced abilities

The `viewer_combat` test `live_reactions_resolve_through_the_networks` runs real
abilities through the same code the game uses: the ability's script plans,
the script runner with a combat result, the target-action routing, the
reaction inputs and the network walk. It traces Slash and the first
ability of the Jedi Knight, Sith Warrior, Smuggler and Agent classes whose
scripts ask the target for a defence.

- Slash plays `OverlayCritDamage` on a hit and a critical hit. A lightsaber
  target hit from the front plays `ad_dg_saber_2h_crit_damage_north`. A
  parried Slash plays no damage overlay.
- Blade Barrage plays `Damage` on a hit, `Parry` on a parry, and `Dodge` on
  a dodge or a miss.
- Mad Dash plays `Damage` on a hit and `Dodge` on a dodge.
- Charged Burst plays `Deflect` when a lightsaber target deflects it.

## Known gaps

- Look-at nodes (`0x6d`) and transition nodes are not read. The combat
  reaction states do not reach them.
- Only the first target of a use gets the script's target actions. The other
  targets of an area attack play no reaction.
- A reaction plays at once when the script's step fires. The client may
  also align it to the attacker's blow in ways not known.
- Creature bodies resolve reactions only when their own action table and
  networks provide the actions.
