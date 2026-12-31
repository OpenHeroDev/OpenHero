# cpal with OpenHero's changes

This folder is a copy of the `cpal` 0.17.3 crate from [RustAudio](https://github.com/RustAudio/cpal), as published on crates.io. It is available under the Apache License 2.0. `LICENSE` holds the licence text. The examples and their dependencies are left out.

`[patch.crates-io]` in the workspace's `Cargo.toml` makes Bevy's audio use this copy.

## OpenHero's changes

All changes are in `src/host/alsa/mod.rs`, are marked "OpenHero change", and only affect Linux.

- **A stream error no longer ends the sound for good.** When the poll of a stream reported an error, the sound thread reported it and polled again at once. Only preparing the stream again clears this error, so the thread kept one processor core busy and the program stayed silent until it was closed. The stream is now prepared again. When that fails, the thread waits 50 milliseconds before the next try.
- **A lost device ends the sound thread.** The program gets one error that says the device is not available.
- **A failed write goes back to the poll.** Before, the thread tried the same write again without an end.

Version 0.18 of `cpal` has a fix for the first one. This copy can go when Bevy uses that version.
