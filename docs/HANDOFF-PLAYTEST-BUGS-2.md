# Second playtest bug list

> This is a record from 23 December 2026, not the current state. The three documents named under Remaining cleanup now give the 6 minute respawn. Current docs: [Status](STATUS.md) and [How combat and movement work](GAMEPLAY.md).

Status on 2026-12-23. The list has nine bugs. Seven are fixed on `main`, and two are work in progress. Nobody has checked the fixes in the running game yet.

## Fixed bugs

| Bug | Commit | What to check in the game |
| --- | --- | --- |
| Helmets did not hide hair | `3eff19d` | A closed helmet hides the hair. Rodians and Trandoshans still show their hands and feet. |
| Dialogue cursor over enemies, and dead enemies that reacted to the mouse | `268558f` | Living enemies show the attack cursor. Emptied bodies do nothing. Friendly characters still talk. |
| Bodies vanished and enemies respawned too fast | `c80c974` | A body stays until its enemy respawns, 6 minutes after death. |
| Overseer Harkun did not advance the Inquisitor's first mission | `84e28a2` | Walking into his new chamber plays his scene and gives The Plight Of The Acolyte. |
| Character creator rotation stutter, and no face zoom | `22a0a45` | Dragging turns the character smoothly. The wheel and the zoom button zoom to the face on Customize. |
| Stretched cast bar background | `f78f985` | The player's cast bar has even, rounded ends. |
| Passengers sat above and behind the taxi seat | `3e3382b` | The passenger sits in the yellow speeder's seat, and gets in and out from the correct side. |

## Work in progress

### Player close-ups that are too tight

No code has changed for this bug, and its cause is not known.

These causes are ruled out:

- **Field of view.** The camera table gives close-ups 23.5 degrees and has no distance values for them. Close-ups already use 23.5 degrees.
- **Field of view overrides.** They are small changes, from -8 to 10 degrees, and only 56 of 55,415 close-ups have one.
- **The usual conversation pose.** The head bone is 0.12 to 0.17 m behind the feet in `dl_idle`. Our camera is placed from the feet, so a normal close-up is slightly looser than the table asks for, not tighter.

These leads are open:

1. The table's notes say that its offsets start at the head bone. `Director::auto_shot` uses only the height of that bone and takes the rest from the feet. Two recorded close-ups of a player agree with the head bone. This makes a shot too tight when a clip carries the head forward, such as `dl_step_in_01` (0.29 m). It can explain only a few shots. Of 10,331 shots whose clip was measured, 125 have a head at least 0.1 m forward. Clips were not found for the other 31,267 shots, or no clip came before them. Following the table would also bring normal close-ups about 0.13 m nearer.
2. Camera actions named `reaction.CLOSE_UP` are ignored, so the previous shot stays on screen. Harkun's conversation has 5 on player lines.
3. `overridePositionX`, `Y` and `Z` are ignored on cameras. Their axes are not known.
4. Shots from a stage's own camera marks have not been measured for the player. A player who does not stand on the expected mark would be framed wrongly.

The next step is to learn which conversation and line looked too tight, then print that line's camera and the player's head position.

### Pieces that stay invisible on Windows

No code has changed for this bug. The suspected cause is that Bevy skips a mesh until its shader pipeline has compiled, which can take longer on DirectX 12. This is not proven, and there is no Windows machine to test on.

The plan has three parts:

1. Prepare the character and garment pipelines behind the loading screen, with a time limit. `crates/viewer/src/blit_warmup.rs` does this for the output pipelines.
2. Keep a body's old look until its new look can be drawn.
3. Log how long pipelines and textures take, so that a Windows player can send a useful log.

`scripts/windows-build.sh check` confirms that the result compiles.

### Remaining cleanup

- `COMBAT-AUDIT-AI-AND-THREAT.md`, `HANDOFF-COMBAT-PARITY.md` and `COMBAT-PARITY-AUDIT.md` still give the old 3 minute respawn and the old body timers.
- The final audit of the whole diff has not been done.
- The live taxi trace has not been run again since its assertions were added. It needs `TAXI_AREAS`.
- `live_dye_matte_black_vulcan_black_and_look_sliders` in the `designer_catalog` test fails. It failed the same way before the helmet fix.

## Inferences and known gaps

- The 6 minute respawn is a chosen value, not one read from the game. A scripted encounter reset still revives enemies at once.
- The creator's easing rate is ours. Playing no turning step there, and keeping the zoom when the page changes, are also our choices.
- The meaning of a taxi's scale value and of its rider bone is inferred. Van passengers still stand at the vehicle's origin. Taxi models do not animate.
- The mission script fix changes how 45,506 condition groups are answered, so scripts in other missions may now run that did not before. Only Harkun's was followed from start to finish.
- `Group::eval_three_valued` still reads a "not" group as "not all of them". The compiled programs mean "none of them". It is used by area exits and by groups that have no program.
- `cast_bar_paths` looks up cast bars by unit id, but the movie's table seems to use portrait numbers. This comes from reading the code and is not fixed.
