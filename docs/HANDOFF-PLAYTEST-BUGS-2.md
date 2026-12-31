# Second playtest bug list

The gaps that remain after the fixes of 31 December 2026 are in [OPEN-BUGS-KNOWN-GAPS.md](OPEN-BUGS-KNOWN-GAPS.md).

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

The cause of the tight shots is not proven. Two faults that left a wrong shot on screen are fixed.

These causes are ruled out:

- **Field of view.** The camera table gives close-ups 23.5 degrees and has no distance values for them. Close-ups already use 23.5 degrees.
- **Field of view overrides.** They are small changes, from -8 to 10 degrees, and only 56 of 55,415 close-ups have one.
- **The usual conversation pose.** The head bone is 0.12 to 0.17 m behind the feet in `dl_idle`. Our camera is placed from the feet, so a normal close-up is slightly looser than the table asks for, not tighter.
- **The place the offsets start from.** The game takes only the height from the head bone and the rest from the feet, as `Director::auto_shot` does. A clip that carries the head forward therefore looks the same in the game.
- **A player who does not stand on the expected mark.** This is too rare to explain the reports.

These faults are fixed:

- Camera actions named `reaction.CLOSE_UP`, `reaction.MEDIUM` and `reaction.OVER_THE_SHOULDER` were ignored, so the previous shot stayed on screen. They now show the one who listens. Harkun's conversation has 5 on player lines. On lines 496 and 498 the game shows Harkun as the player answers, and OpenHero kept the shot it had before.
- `overridePositionX`, `Y` and `Z` were ignored on cameras. They now move the camera along the stage's own axes.

One difference remains. In a staged scene the game uses the stage's own close-up cameras, and OpenHero uses the camera table. Following the game would make most close-ups tighter, so this was left alone. Section 13 of [CUTSCENE-AUDIT.md](CUTSCENE-AUDIT.md) has the numbers.

The next step is to play Harkun's lines 496, 498 and 675 and compare them with the game. If a close-up still looks too tight, note its conversation and line, then print that line's camera and the player's head position.

### Pieces that stay invisible on Windows

The cause on Windows is not proven, and there is no Windows machine to test on. The known ways to lose a piece are closed or named in the log. None of this has been played yet.

- **Pieces that were never tried again.** Bevy forgot a mesh whose vertex data was not on the graphics card in the frame it looked. The mesh then stayed invisible until it left the view and came back. The same happened to its shadow. `third_party/bevy_pbr` now tries it again in the next frame.
- **A second check.** `crates/viewer/src/piece_watch.rs` looks once a second at every piece the cameras see. It puts back the pieces that Bevy lost.
- **Shaders of unseen pieces.** `crates/viewer/src/piece_ready.rs` asks for them behind the loading screen for at most 1.5 seconds. The loading screen's own limit of 10 seconds still holds. It covers the main picture and not the shadows.
- **Changes of look.** `crates/viewer/src/look_swap.rs` keeps the old body until every piece of the new one can be drawn, for at most 3 seconds. Changes of gear and of the class loadout, the character creator, the character window's preview and the player model option use it.
- **The log.** Lines that start with `invisible pieces:` name a pipeline that failed, a pipeline that is not ready after 5 seconds, and a piece that is left out for 5 seconds. Each line also names the graphics card, the graphics API and the driver. Each problem is logged once.

The next step is a log from a Windows player who sees the fault. If it has no `invisible pieces:` line, the piece was drawn, and the fault is in the mesh, the pose, the material or the visibility of the body instead.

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
