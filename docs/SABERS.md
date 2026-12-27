# Built lightsabers

A character can carry a lightsaber built from parts, at the Lightsaber
Workbench in the Character menu. Nothing changes until a character has built
one.

OpenHero comes with 80 parts, in `data/saber-parts`: the S.A.B.E.R. system by
Joshua Crum (Brisingr42), under CC BY-SA 4.0. Addons can add more.

> **For later:** this is meant to be an optional addon, off by default, as
> SWTOR has no such feature. The parts are built in for now so that it is easy
> to try. To change it, move `data/saber-parts` into an addon's `saber-parts/`
> folder and take out `catalog::built_in`. The rest already works from
> addons. See [issue 174](https://github.com/OpenHeroDev/OpenHero/issues/174).

**Status:** hilts are built at a workbench, saved per character and drawn in
place of the equipped saber. The workbench and the hilts have been drawn
offscreen with the game's character shader, but not yet checked in a running
game. The plan is in
[issue 174](https://github.com/OpenHeroDev/OpenHero/issues/174).

## The workbench

Open it with **Lightsaber Workbench** in the menu bar's Character menu.

![The workbench's Parts tab](images/saber-workbench-parts.png)

- **Parts** pulls the hilt apart at one section and shows the parts before and
  after the picked one. A section that has only one part is left out.
  On a double-bladed hilt with two shrouds, the **Connector** button takes out
  the connector, so the shrouds join each other, or puts it back.
- **Materials** sets the main area and the accents of the whole hilt or of one
  section.
- **Blade** shows the whole saber lit and sets the blade's colour. There are
  12 of the game's own crystal colours. **From Crystal** keeps the colour of
  the equipped saber's crystal. The glow is plainer than the game's own.
- **Save** puts the hilt in the character's hand at once. **Use the Game's
  Hilt** takes it away again. A hilt that was not saved is still on the
  workbench when it is opened again, until the game closes.

| | Keyboard and mouse | Gamepad |
| --- | --- | --- |
| Change tab | Q, E | LB, RB |
| Change section | Z, X (also Left, Right on Parts) | LT, RT |
| Change part | Up, Down, mouse wheel | D-pad |
| Change material | Left, Right | D-pad |
| Main area or accents | Up, Down | D-pad |
| Connector in or out | C | LS |
| Change blade colour | Left, Right | D-pad |
| Turn the hilt | Drag | Right stick |
| Nearer or farther | Mouse wheel (not on Parts) | |
| Blade on or off | B | Y |
| Random hilt | R | X |
| Save | F | A |
| Close | Esc | B |

Both hands get the same hilt. A design file with a different hilt for the off
hand keeps it.

The code is in `crates/saber_parts/src/bench.rs` (what the buttons do) and
`crates/openhero/src/flash/saber_bench/` (the window). To draw the window to
pictures without the game:

```bash
SABER_PARTS=<saber-parts folder> SABER_OUT=<folder> cargo test -p openhero saber_bench_pictures -- --ignored
```

## From the command line

1. `tor saber` lists the parts.
2. `tor saber random <character>` builds that character a saber from random
   parts. `<character>` is the name of their folder in the settings folder's
   `saves`. Add `--double` for a double-bladed one, and `--seed <number>` to
   get the same one again.
3. Start the game with a lightsaber equipped.
4. `tor saber off <character>` puts the game's own saber back.

## What the equipped saber still decides

Only the hilt's look and the blade's colour change. The equipped saber keeps
its numbers, its sounds, its blade's effects and where it is stowed.

The built hilt is made as long as the equipped saber's own, so it sits in the
hand and on the belt as that one does. The parts are the size of a real hilt,
and the game's hilts are longer and thicker. A hilt is made at most 1.4 times
as large as its parts, and never smaller than they are. A hilt of few or short
parts can therefore be shorter than the equipped saber's.

Without a picked colour the blade has the equipped crystal's. A player's saber
with no crystal has a blue blade.

The blade
leaves the built hilt from the same point as the game's own hilt, so the hand
stays the same distance below it. A hilt too short for that moves down until
the hand is on it. A double-bladed hilt is centred between the game's two
blades.

The equipped saber keeps its own look, and the log says why, when:

- a part of the built hilt is missing or cannot be read;
- a double-bladed hilt meets a single-bladed saber, or the other way round;
- the equipped weapon is not a lightsaber.

## `saber.txt`

The design is saved in the character's save folder, and is copied into and out
of save slots with their gear:

```text
hand mainhand
size 1
blade green
part hex_pommel black brass
part hex_shroud black brass
part bane_emitter black brass
```

Parts are listed from the hilt's lower end up. After each part's name come the
materials of its main area and of its accents. `turned` at the end of a line
turns the part over, for the lower half of a double-bladed hilt.
`hand offhand` starts a second hilt. `size` (0.5 to 2) scales the hilt
from the length of the equipped saber's own.

`blade` is the blade's colour: `red`, `orange`, `yellow`, `green`, `mint`,
`cyan`, `blue`, `purple`, `magenta`, `white`, `black-red` or `black-blue`
(`crates/saber_parts/src/blade.rs`). Without that line the blade has the
equipped saber's own colour.

The materials are `steel`, `silver`, `gunmetal`, `black`, `brass`, `gold`,
`copper`, `red`, `blue`, `leather`, `rubber` and `ivory`
(`crates/saber_parts/src/finish.rs`).

## An addon with parts

```text
override/
  my-hilts/
    addon.txt
    LICENSE.txt
    saber-parts/
      parts.txt
      hex_shroud.glb
      hex_shroud_mask.png
      ...
```

`scripts/convert-saber-part.py` makes the `.glb` and its `_mask.png` from an
STL ([DEVELOPMENT.md](DEVELOPMENT.md)). A part's file name is its name in a
design. `parts.txt` credits whoever made them:

```text
author Joshua Crum (Brisingr42)
license CC BY-SA 4.0
source https://ko-fi.com/brisingr42
name hex_shroud Hex Grip
both-ends sentinel_shroud
crossguard oath_emitter
```

`name` gives a part the name a player reads; without it, `hex_shroud` reads as
"Hex Shroud". `both-ends` lists the shrouds that join at both ends, so that a
double-bladed hilt needs only one of them. `crossguard` lists the emitters
with a guard that sticks out along the X axis. OpenHero draws those turned a
quarter of the way round the hilt. Every part in a folder has the same
credit, so parts by different people go in different addons.

A plain connector is always there (`plain_connector`). An addon's own are used
beside it.

## Looking at hilts without the game

```bash
cargo run -p viewer_bodies --example saber_preview -- <saber-parts folder> out.png 1 2 d3
```

This draws random hilts 1 and 2 and double-bladed hilt 3 with the character
sheet's lighting. A saved `saber.txt` can be given in place of a number.
