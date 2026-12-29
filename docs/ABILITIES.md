# Abilities

Where an ability's facts come from, and what is ours rather than the game's.
There is no list of abilities in this repository: names, tooltips and numbers
are the game's own content and are read from the player's install.

## Read from your install, at run time

`swtor_combat_data::abilities` reads one ability from the `abl.*` objects in your
install. An ability's identity is the id the install gives it — its `abl.…`
name, hashed once (`play::rotation::ability`) — so a binding survives a patch
that renames or renumbers. Its numbers are the GOM fields checked against real
abilities in `fmt_swtor::gom::known` (`docs/REFERENCES.md`):

| Fact | Field |
|---|---|
| cooldown, seconds | `cooldown` |
| Force cost | `force_cost` |
| class resource cost (Focus, Rage, …) | `action_point_cost` |
| maximum range, in units of 10 m | `max_range` |
| the animation it plays | `animation` |
| cast time, seconds | `casting_time` (`ablCastingTime`) |
| channel time, seconds | `channeling_time` (`ablChannelingTime`), with `effTickInterval` between its ticks |
| global cooldown, seconds | `global_cooldown` (`ablGlobalCooldownTime`) and `effGCD` |
| energy cost, out of 100 | `energy_cost` (`ablEnergyCost`) |
| direct damage | its rank's damage actions (type 91): coefficient, standard-health share, amount modifier |
| healing | its rank's healing actions (type 12): the same three numbers |
| a stun, and how long it lasts | an effect action of type 6, lasting the effect's `effDuration` |
| a slow, and how far it cuts speed | an effect action of type 16 whose multiplier is under 100%, lasting the effect's `effDuration` |
| the scripts it plays | appearance actions (type 3, string 8) naming `epp.…` scripts |
| the level it trains at | `ablAbilityDataRequiredLevel` in the class package entry |
| an enemy's priority and chance for it | `ablAbilityDataPriority` and `ablAbilityDataAIChanceToUse` |
| the standard-health amount it multiplies | the damage or healing table at the level the ability is trainable at (the `/<level>/<rank>` suffix), read by `swtor_combat_data::combat` |

`tor ability <abl.…|short name|id>` prints all of it for one ability, and
`--json` prints the same numbers for a script or a diff between two patches;
its animation is the key a motion is bound by (see below). `tor combat
<abl.…|short name|id>` goes one step further: it reads the standard-health
table at the ability's trainable level and prints the range its numbers come
to, with a character's bonus damage added in.
`tor ability <abl.…|short name|id> --fields` prints the record itself: every
field with its id, its type and its value, indented by depth. That is how a
field id gets settled on one real ability instead of a walk of the whole GOM;
the candidate ids for cast time, channel time, global cooldown and the target
rule are in `docs/REFERENCES.md` with the commands, and an id
`fmt_swtor::gom::known` has named shows its name beside the id.
Nothing is copied into the repo, and no test holds game data: the reader's
tests build their own records.

## The class package, and how an enemy picks

A player class's abilities live in its base package, `apc.<class>.base`. An
NPC's live in an `apn.…` package: its `npc.…` record names a `class.npc.…`
package (`npcClassPackage`), and that names the `apn.…` package
(`chrAbilityPackage`). 12,574 NPC records also name packages of their own
(`npcAbilityPackages`, `0x4000_004e_c802_b2a8`, a list). The enemy fights with
all of them together: the class package first, then its own. That they add up
is how swtor-dx12-emu reads them (emulator only). `swtor_combat_data::loadout` reads
both.

A package keeps its abilities in one map, `ablPackageAbilitiesList`. Each
entry's key is an ability record's id, and its value holds three numbers:

| Fact | Field | Id |
|---|---|---|
| the level it trains at | `ablAbilityDataRequiredLevel` | `0x4000_0002_eeb6_a65c` |
| an enemy's priority for it | `ablAbilityDataPriority` | `0x4000_000a_71b3_36b1` |
| an enemy's chance to use it, in percent | `ablAbilityDataAIChanceToUse` | `0x4000_0002_eeb6_a65f` |

The names come from swtor-dx12-emu's generated field table (`GomFields.kt`),
and the order an enemy works its list in comes from that project's NPC
rotation (`CachedPopulation.kt`). The ids are the ones beside the code in
`swtor_combat_data::loadout`.

The order has two parts. An enemy tries the highest priority first, and
within one priority the chance-gated specials come before the sure attacks,
so a basic attack never starves them. A chance below 100% is rolled each
time that ability could be used, and a failed roll passes to the next ability
in line. A missing chance is read as 100, and so is a number outside 1 to
100. An enemy with no attack it always uses also gets the generic NPC basic
attack, last in line: `abl.flurry.npc.melee` for a swordsman and
`abl.flurry.npc.ranged` for a rifleman.

`tor loadout <class|npc.…|apc.…|apn.…>` prints every ability in a package
with its level, priority, chance, range, cooldown, stun, slow and cost, and
`--sim` prints the bar the viewer builds from it.

## Crowd control, healing and resources

An ability's damage, healing, duration and target shapes usually sit on its
effect records, which its own record lists by id (`ablEffectIDs`), rather
than on the ability's own record. `Ability::with_effects` folds them in.

- **A stun** is an effect action of type 6. Its target cannot act or move for
the effect's own duration (`effDuration`, `0x4000_0000_2f5d_7053`), and a cast
it had started breaks.
- **A slow** is an effect action of type 16 whose multiplier (parameter 5) is
above 0 and below 100%. It cuts the target's speed to that percentage for the
same duration. Action 16 at 100% or more is a speed-up and is not read as a
slow.
- **A heal** is an action of type 12, read with the same coefficient,
standard-health share and amount modifier a damage action has. Damage is
type 91, and type 8 is weapon damage. `ActionKinds` holds those three
defaults, and an experiment can replace them.
- **A heal's recipient** is the friendly unit it was aimed at, or else the
friendly unit its caster targets. With an enemy, a dead unit or nothing
targeted, the heal goes to its caster. `World::heal_recipient` decides this for
the simulation, and the effects of the heal's use play on the same unit.
- **Energy** is `energy_cost` (`ablEnergyCost`, `0x4000_0000_3d2e_421d`), out
of 100. It is the Trooper's, the Smuggler's and the Imperial Agent's resource. An ability that
carries a Force cost and an energy cost both is reported with its Force cost.

These are ours rather than the game's:

- **The Trooper's, Smuggler's and Agent's pool.** It holds 100 points, starts
  full, and comes back faster the more is left: 5 points a second at 60 or more,
  3 at 40 or more, 2 at 20 or more, and 1 below that. The three steps and the
  four rates are settings in
  `data/combat/practice.txt`, because no record names them yet.
- **An enemy's health.** It is a standard enemy's health at the enemy's level
  times a rank ratio: 40% for weak, 100% standard, 310% strong, 600% elite, and
  4,000% for a champion or a boss. swtor-dx12-emu measured the ratios in
  captured fights, and a standard enemy's health from level 1 (75) to 10 (450).
  Above that it is a share of the player's base health that falls from about 35%
  to 22% at level 50 (`arsenal::npc_base_health`). The ratios are settings. The
  40,000 points in `practice.txt` are used only without the install's table.
- **A boss ignores a stun.** That is our reading of how the game treats a
  boss's control immunity, and it is not settled against a record. A slow
  still lands on a boss.
- **An enemy's weapon attack with no share of its own** uses a tenth of its
  coefficient, the same rule a player's attack uses. Without it, an enemy's
  basic attack came to the 21,000 a full coefficient hits for at level 75.
  It is `[verify]` against a captured parse.

## Ability animations

An ability's effect records name the scripts it runs, through appearance
actions (type 3, string parameter 8). A script's name starts with `epp.`, and
`swtor_combat_data::actions` reads the actions it makes its caster and its target
play, then joins each one to the humanoid action table (`am_humanoid.xml`).

- **An action the table gives a clip plays that clip.** Most actions do.
- **The rest name a state in an animation network.** The body reads the
network its action table names for its weapon and walks the network's graph
from that state to one clip, using its own inputs (its weapon, its stance,
and the attacker's side for a reaction). `SaberSpecial2Attack4` resolves to
`cb_saber_sp2_attack_right_4` this way, and `RangeShoot` to a rifle shot.
`docs/MORPHEME-NETWORK-GRAPH.md` describes the graph.
- **A body only plays a clip that fits its weapon.** A name holding a weapon
token is offered only to that weapon, and a name holding none plays for
anyone. A double-bladed saber clip never plays on a single blade.

`tor plays <abl.…|short name|id>` prints what an ability's scripts ask for,
action by action, and `tor clips --list <text>` searches the install's clip
names so a line can be written from real ones.

### Not identified yet

These are `[verify]` work against a real install, looked up by hand the way the
numbers above were. The catalog does not guess them:

- which standard-damage table key an enemy of each rank uses. The install's
  tables hold ten keys. The player's is 7, the game's own toughness value for a
  player. The keys of the ranks are still a guess, so all of them are a setting
  (`data/combat/standard_keys.txt`, `$OPENHERO_STANDARD_KEYS`) instead of a
  constant, and `tor combat` prints every key at the levels abilities train
  at so one tooltip settles it;
- the network node types the graph walker does not read yet (look-at and
  pitch nodes, and transitions), which the combat states do not reach.

The umbrella groups of `docs/DESIGN.md` §16 are filled in from these once they
are known, by our own classification of what the fields say — never by a
written list of abilities.

## Class, discipline and level come from the packages

An ability record does not name a class. The packages do. Each
`apc.<class>.base`, `apc.<class>.<advanced>.base` and
`apc.<class>.<advanced>.<discipline>` record holds `ablPackageAbilitiesList`, a
map from an ability's object id to an entry naming the level it is granted at.
`apc.….<discipline>_mods` holds the discipline path's tiers, and
`apc.<class>.<advanced>.utility` the utility pool.

`crates/swtor_world/examples/ability_map.rs` reads all of them and prints each
ability with the level it unlocks at, its record name and its name from the
English `str.abl` table. The walk runs in about six seconds. It is an example,
not part of the catalog: `swtor_combat_data::loadout` reads the same packages to
build a class's bar, and reads the entry's other numbers with them.

The field ids, the string-table trap, the checks made against the install and
the commands to reproduce all of it are in
[`ABILITY-PACKAGES.md`](ABILITY-PACKAGES.md), written for the ability reader
that comes next.

## Ours: the motion vocabulary

`data/abilities/motions.txt` (`play::motion`) is the one ability-adjacent file
that ships, and it holds no game content. It names the small set of body
motions abilities share — one overhead chop plays for a dozen abilities — so a
clip can be bound once and played by every ability that shares the motion.

- **The motions and what the body does** are our own design and our own words.
- **A motion's clip** comes from the player's install and is never shipped.
- **A motion is bound to an animation, once.** Each `abl.…` record carries the
  animation it plays, and one binding covers every ability that plays it, on
  both factions. `tor motions` groups your install's abilities by that field
  and prints the groups — animation, how many abilities play it, and the
  motion already bound to it — so the animation is chosen from what your files
  hold rather than typed from memory (`--all` lists each group's abilities,
  `--json` prints the same for a script).
- **A motion's abilities are then filled in from the install**, keyed by the
  id it gives each one, and are never written down. The shipped file binds no
  animation at all.
- **Your own motions file is read over the compiled one**, motion by motion: a
  motion it names replaces the shipped entry whole (its clip and animations),
  so a binding works without a rebuild. Put it at `$OPENHERO_MOTIONS`, or at
  `motions.txt` in OpenHero's settings folder (`$OPENHERO_SETTINGS`, else the
  platform's data folder). A broken file is reported and the compiled
  vocabulary is used for that run. `tor motions` and `tor ability` both read
  your file this way, so `tor ability` shows the motion an ability's animation
  is bound to.

Casts, channels and instants are properties of an ability, not the motion:
most motions can be used by any of the three, and the clip is what decides how
long it runs.

## Not in the repo

- No ability names, tooltips or effect lists.
- No boss or encounter mechanics, and no written "answers": a fight's
  mechanics are the abilities its units cast, which are in the install, and a
  strategy is not ours to copy from a guide.
- No companion roster or role kits: the roster is the install's own
  `npc.companion.*` records (`swtor_story::companions`, `tor companions`), and
  what a companion can do is the game's own ability data.
