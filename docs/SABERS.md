# Built lightsabers

A character can carry a lightsaber built from parts, at the Lightsaber
Workbench in the Character menu. Nothing changes until a character has built
one.

OpenHero comes with 83 parts, in `data/saber-parts`: the S.A.B.E.R. system by
Joshua Crum (Brisingr42), under CC BY-SA 4.0. Addons can add more.

> **For later:** this is meant to be an optional addon, off by default, as
> SWTOR has no such feature. The parts are built in for now so that it is easy
> to try. To change it, move `data/saber-parts` into an addon's `saber-parts/`
> folder and take out `catalog::built_in`. The rest already works from
> addons. See [issue 174](https://github.com/OpenHeroDev/OpenHero/issues/174).

**Status:** hilts are built at a workbench, saved per character and drawn in
place of the equipped saber. Both have been used in a running game. The plan
is in
[issue 174](https://github.com/OpenHeroDev/OpenHero/issues/174).

## The workbench

A character with a lightsaber in each hand can build a hilt for each. **Both
Hands**, **Main Hand** and **Off Hand** at the left of the tabs pick which hilt
is on the workbench. Both hands have the same hilt until one of them is picked.
Going back to **Both Hands** gives both the hilt that is on the workbench. A
hilt for the off hand is always single-bladed.

**Equipped**, at the right of the tabs, shows the lightsaber the character has
equipped in that hand in place of the built hilt. When an outfit in the
wardrobe has a lightsaber of its own, it is that one, as on the character's
body. The blade can be turned on there, and the saber can be turned around, but
nothing can be changed. Any tab goes back to the built hilt. When there is no
lightsaber in the hand, the window says so.

Open it with **Lightsaber Workbench** in the menu bar's Character menu.

![The workbench's Parts tab](images/saber-workbench-parts.png)

The three tabs stand on the panel of the page. The sections of the hilt are
buttons at the top of that panel, and the one that is picked has a gold rim. A
faint grid lies behind the hilt.

- **Parts** pulls the hilt apart at one section and shows the parts before and
  after the picked one. A section that has only one part is left out.
  On a double-bladed hilt with two shrouds, the **Connector** checkbox takes out
  the connector, so the shrouds join each other, or puts it back.
- **Materials** sets the main area and the accents of the whole hilt or of one
  section.
- **Blade** shows the whole saber lit and sets the blade's color, effect and
  tuning.
  - **Color** has every blade colour that a color crystal of the game has, each
    once. In December 2026 there were 113. Each has the icon of a crystal with
    that colour. Many crystals share an icon, so the strip under the icon shows
    the blade from the edge of its glow to its middle. **From Crystal** is the
    first of them, marked "Own". It keeps the colour of the equipped saber's
    crystal.
  - **Effect** has the 12 blades of the game that look different from each
    other, such as the Unstable Arbiter's. **From Lightsaber** keeps the blade
    of the equipped saber.
  - **Tuning** has 31 of the game's weapon tunings, such as Lightning. A tuning
    plays around the blade and the hilt.

  A blade that is on is the game's own effect with the picked colour, effect
  and tuning, as the character will have it. It makes no sound at the
  workbench. Its glow is weaker there than in the world, because the picture
  has no bloom.
- **Save** puts the hilt in the character's hand at once. **Use the Game's
  Hilt** takes it away again. A hilt that was not saved is still on the
  workbench when it is opened again, until the game closes.

| | Keyboard and mouse | Gamepad |
| --- | --- | --- |
| Change tab | Q, E | LB, RB |
| Change hand | H | RS |
| Equipped lightsaber or built hilt | V | View |
| Change section, or color, effect and tuning | Z, X (also Left, Right on Parts, and Up, Down on Effect and Tuning) | LT, RT |
| Change part | Up, Down, mouse wheel | D-pad |
| Change material | Left, Right | D-pad |
| Main area or accents | Up, Down | D-pad |
| Connector in or out | C | LS |
| Change the picked color, effect or tuning | Left, Right | D-pad |
| Color in the row above or below | Up, Down | D-pad |
| Turn the hilt | Drag | Right stick |
| Nearer or farther | Mouse wheel (not on Parts) | |
| Blade on or off | B | Y |
| Random hilt | R | X |
| Save | F | A |
| Close | Esc | B |

The code is in `crates/saber_parts/src/bench.rs` (what the buttons do) and
`crates/openhero/src/flash/saber_bench/` (the window). The colours are read
from the install in the background when the workbench is first opened
(`colours.rs`). Until then, and without an install, there are 12.

The grid behind the hilt (`grid.rs`) is one picture with as many pixels as the
display area. It is made again only when the display area changes its size. The
camera of the hilt draws on a clear background, so the grid shows around the
hilt.

The blade at the workbench is lit by `viewer_bodies::custom_saber::light_apart`
on points that belong to no body. It carries the `DrawnApart` mark, which keeps
everything it draws on the workbench's render layer and turns it towards the
workbench's camera. This command checks every effect and tuning for that. It
needs the SWTOR install:

```bash
cargo test --release -p viewer_fx --test fx_pipeline_traces trace_23 -- --ignored --nocapture
```

To draw the window to pictures without the game (a blade that is on is not in
them, because its effect comes from the game's files):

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

Only the look of the hilt and of the blade changes. The equipped saber keeps
its numbers, its sounds and where it is stowed. It also keeps its blade's
effect, unless another one is picked. A picked effect brings the sounds that
belong to it.

Some effects were made for one hilt of the game, with models and lights at
places that only that hilt has. A built hilt leaves those out.

The built hilt is made as long as the equipped saber's own, so it sits in the
hand and on the belt as that one does. The parts are the size of a real hilt,
and the game's hilts are longer and thicker. A hilt is made at most 1.4 times
as large as its parts, and never smaller than they are. A hilt of few or short
parts can therefore be shorter than the equipped saber's.

Without a picked colour the blade has the equipped crystal's. A player's saber
with no crystal has a blue blade.

The blade leaves the built hilt from the same point as the game's own hilt, so
the hand stays the same distance below it. A hilt too short for that moves
down until the hand is on it. A double-bladed hilt is centred between the
game's two blades.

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
effect unstable
tuning lightning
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
(`crates/saber_parts/src/blade.rs`). Every other colour is `hue-` and the name
of its gradient in the game's effect hue table, such as `hue-teal_black`.
Without that line the blade has the equipped saber's own colour. A colour that
the install does not have is left out, and the log says so.

`effect` is the look of the blade: `standard`, `unstable`, `twisted-fang`,
`tulak-hord`, `darth-nul`, `tau`, `revan`, `derelict`, `tythian`, `furious`,
`gray-helix` or `conqueror`. Without that line the blade has the equipped
saber's own effect.

`tuning` is the effect around the blade: `lightning`, `volatile`,
`executioner`, `overcharged`, `incinerator`, `light`, `dark`,
`dark-channeling`, `indigo-fog`, `gravity`, `dread-seed`, `embers`, `blossom`,
`laser`, `gemini`, `galactic`, `technolith`, `holographic`, `holoshield`,
`riot`, `damaged`, `creep`, `rakghoul`, `geonosian`, `ood-bnar`, `hover-light`,
`repair-droid`, `strap`, `flare`, `festive` or `snowfall`. Without that line
there is none.

Both lists are in `crates/saber_parts/src/effect.rs`. When the install has no
file for a picked effect or tuning, the log says so and it is left out. The
Nightmare Dread Seed tuning is not in the list, because the game has no file of
it for a single-bladed lightsaber.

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
blade bane_emitter 60
```

`name` gives a part the name a player reads; without it, `hex_shroud` reads as
"Hex Shroud". `both-ends` lists the shrouds that join at both ends, so that a
double-bladed hilt needs only one of them. `crossguard` lists the emitters
with a guard that sticks out along the X axis. OpenHero draws those turned a
quarter of the way round the hilt. `blade` gives the height in millimetres above
an emitter's lower joint at which its blade starts. Without it, OpenHero
measures the opening on the model. Every part in a folder has the same
credit, so parts by different people go in different addons.

A plain connector is always there (`plain_connector`). An addon's own are used
beside it.

## Looking at hilts without the game

```bash
cargo run -p viewer_bodies --example saber_preview -- <saber-parts folder> out.png 1 2 d3
```

This draws random hilts 1 and 2 and double-bladed hilt 3 with the character
sheet's lighting. A saved `saber.txt` can be given in place of a number.

## Checking the effects and tunings

This lights a built saber with every effect and tuning, single-bladed and
double-bladed, and prints what is drawn. It needs the SWTOR install.

```bash
cargo test --release -p viewer_fx --test fx_pipeline_traces trace_19 -- --ignored --nocapture
```

`OPENHERO_TRACE_SABER=unstable,lightning` in front of the command picks some of
them. `cargo run --release -p cli --example saber_looks` lists every tuning and
blade effect of the install, with the items that have them.
