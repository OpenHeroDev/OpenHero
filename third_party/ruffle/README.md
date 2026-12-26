# Ruffle, trimmed for OpenHero

This folder is a copy of part of [Ruffle](https://github.com/ruffle-rs/ruffle), the open-source Flash Player emulator. OpenHero uses it to run SWTOR's own interface movies, which are Scaleform (Flash) movies written in ActionScript 2.

Ruffle is dual-licensed under the MIT licence and the Apache 2.0 licence. `LICENSE.md` holds the licence text. Ruffle's copyright belongs to the Ruffle LLC and its contributors.

## Upstream

The copy was taken from Ruffle's `master` branch at commit `7c5551fc`, dated 1 December 2026. Only the crates the player core and its wgpu renderer need are kept. These are `core`, `core/common`, `core/macros`, `swf`, `flv`, `wstr`, `render`, `render/naga-agal`, `render/naga-pixelbender`, `render/pixel_bender`, `render/wgpu` and `video`. Tests, benchmarks, the desktop and web players and the tools were left out.

## OpenHero's changes

Each change is marked "OpenHero patch" in the code.

- **Local imports load at once.** A movie that imports symbols from a local movie loads that movie immediately and preloads it to the end (`core/src/display_object/movie_clip.rs`). Flash Player and Scaleform behave this way for movies on disk. SWTOR's interface attaches imported symbols in `onLoadInit`, so they must exist by then.
- **Scaleform load order.** When `loader::SCALEFORM_LOAD_ORDER` is set, a movie loaded into an ActionScript 2 clip builds its first frame, and runs its children's constructors, `onLoad`s and frame scripts, before `onLoadComplete` is broadcast (`core/src/loader.rs`). SWTOR's windows look up their child clips by name in that handler and add their listeners to them.
- **Unloading calls off a load.** `unloadClip` and `unloadMovie` also stop a load into that clip, or into a clip inside it, that has not finished (`core/src/loader.rs`). Without this the movie arrived after its window had closed and stayed on the stage. `onLoadError` is not sent for it.
- **Text translator.** `external::TEXT_TRANSLATOR` lets the host replace text when a text field is set, as Scaleform's Translator does (`core/src/display_object/edit_text.rs`). SWTOR writes keys such as `loc:5:targetbar` this way.
- **Host-served files.** `backend::navigator::LOCAL_FILES` lets the host supply the bytes of a local file, so movies come straight from the game's archives.
- **Host calls into ActionScript.** `external::call_avm1_path`, `set_avm1_path`, `get_avm1_path` and `dump_display_tree` let the host call a movie's functions and set its variables, as Scaleform's Invoke and SetVariable do.
- **Host pictures.** `external::IMAGE_PROVIDER` lets the host supply the picture for a `BitmapData.loadBitmap` name that starts with `img://` (`core/src/avm1/globals/bitmap_data.rs`), as Scaleform's image loader does. SWTOR loads ability icons as `img://gfx/icons/<name>.dds:<width>,<height>` and portraits as `img://rtt_<name>`.
- **Blank strings stay blank.** `call_avm1_path` and `set_avm1_path` pass strings to the movie unchanged (`Value::into_avm1_direct`). Flash Player's ExternalInterface turns an empty or all-space string into "null" for movies before SWF 9, and Ruffle copies that for its own ExternalInterface. Scaleform's Invoke has no such rule, and without this change SWTOR's class line printed "null" when the viewer sent it a blank.
- **Scaleform text extensions.** AVM1 `TextField` takes Scaleform's `shadowColor`, `shadowAlpha`, `shadowBlurX`, `shadowBlurY`, `shadowStrength`, `shadowQuality`, `shadowAngle`, `shadowDistance` and `shadowKnockOut`, drawn as one glow (or a drop shadow when the distance is not 0) after the script's own `filters`; `textAutoSize` ("shrink", and "fit" as a shrink) lays text that overflows its box out smaller, down to half; `verticalAlign` places text inside a taller box (`core/src/avm1/globals/text_field.rs`, `core/src/display_object/edit_text.rs`). SWTOR's labels rely on all three: almost every one has a black edge.
- **Text colour alpha.** A text field is drawn at the alpha of the colour in its `DefineEditText` tag (`core/src/display_object/edit_text.rs`); an HTML `<font color>` changes only the RGB. Flash Player ignores that alpha, Scaleform does not: SWTOR dims a disabled tab's label this way (its disabled frame's field is `#21BDDF` at alpha 76).
- **Scaleform text height.** With `loader::SCALEFORM_LOAD_ORDER` set, a text field's laid-out height leaves out the leading Flash Player adds under a single or last line (`core/src/html/layout.rs`), as Scaleform measures text. SWTOR sizes its buttons from that height, so the options window's rows were 2 px too far apart.
- **Stable Rust.** `swf/src/read.rs` carries a small stand-in for `std::mem::DropGuard`, so the crates build on Rust 1.98.
- **No Java.** `core/build.rs` copies the ActionScript library from `core/prebuilt/` instead of compiling it, because compiling it needs Java. The files were built from this copy's own sources.
- **Offscreen picture budget.** Temporary textures for cached and filtered pictures are freed during a frame once they pass 256 MB (`trim_offscreen_pool` in `render/wgpu/src/backend.rs`). Ruffle keeps them all until the frame ends, and reuses one only for a picture of exactly the same size.
- **Unchanged frames are left out.** Ruffle asks for a frame after every step of the timeline, whether or not the step changed the picture. `submit_frame` compares the drawing commands with those of the frame its texture holds (`CommandList::draws_the_same` in `render/src/commands.rs`) and draws nothing when they match and no texture was written since (`drawn_frame` in `render/wgpu/src/backend.rs`). `Player::render` answers whether it drew. A host that writes into a texture itself calls `Player::request_render`, and new backend code that writes one must clear `drawn_frame`.
- **Logging.** Library errors name the movie they happened in, and local fetches log their URL under the `fetch` target.
