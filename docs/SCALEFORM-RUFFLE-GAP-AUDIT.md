# Scaleform and Ruffle gap audit

This document lists every known difference between OpenHero's copy of Ruffle and the Scaleform player that SWTOR uses. Ruffle is an open source Flash player. Scaleform is the commercial Flash player inside the game. OpenHero runs the game's own interface movies in Ruffle, so each difference can change how the interface looks or behaves.

The audit was made on December 29, 2026. It changed no code, and nothing was built. **No finding was tried in the running game.** Every visible effect was worked out by reading code, and each important finding has a check that would prove it.

## Scope and method

- The game uses Scaleform 4.1.19 and presents itself to movies as Flash Player 8.
- The audit covers the game's 448 interface movies. 444 of them use ActionScript 2 and 4 use ActionScript 3.
- Workers first listed what Scaleform offers, what the movies use, what our copy does and what Autodesk documents publicly. Other workers then compared the script engine, text, input, drawing and the host bridge. A last sweep matched every feature the movies use against those reports.
- No leaked Scaleform source code was used. Facts about the game's player come from its observable behaviour, the shipped client and Autodesk's public documentation. This document describes behaviour only.
- The code was read at commits `6788d0b` and `d075edb`. The Ruffle copy is the same in both.

A finding is **confirmed** when both sides were read. It is **inferred** when one side rests on documentation, on names or on reasoning. A Scaleform feature that no movie uses is not counted as a gap. Some low findings concern rare values of features that the movies do use, and they say so when no affected place was found.

## Summary

The audit found 121 differences, after findings that describe the same problem were merged.

| Severity | Findings |
| --- | ---: |
| Critical | 0 |
| High | 7 |
| Medium | 30 |
| Low | 84 |
| Total | 121 |

The severity levels mean the following:

- **Critical:** the interface stops working. No finding is rated critical.
- **High:** a player can see or hit the problem in normal play, or a feature refuses to work.
- **Medium:** the problem is limited to some windows, or its effect is smaller or not traced to one screen.
- **Low:** the effect is small, rare or not known in any movie.

### Windows that no longer run as movies

OpenHero draws some of SWTOR's windows itself. They are the character sheet with its disciplines, the inventory, the abilities window, the vendor window, the Escape menu, the preferences and the character creator. A gap in one of those movies does not reach the player today. Every high and medium finding therefore has a line named "Reachable today". It was worked out from the code and not by playing.

**CLIK** appears in several findings. It is the library of buttons, lists and text boxes that Scaleform supplied and that is built into the movies.

### Features that need no work

Four groups of features turned out to need no work:

- The movies use no sound or video tags, so those missing parts of Scaleform do not matter.
- All 61 script instructions that the movies use are implemented. The differences are in rare values.
- The blur, glow and shadow filters, the masks, the gradients and the font library match.
- `setImageSubstitutions` is missing, but the movies never give it any pictures.

### Suggested order of work

1. **Small fixes for high findings.** These are RD-15 (missing pictures) and HB-01 (interface profiles).
2. **Small fixes for medium findings.** These are IF-12, TF-02, TF-03, SC-18, GS-09, IF-01, IF-03, GS-02, GS-04, HB-02, HB-14, RD-16, SR-03 and TF-06.
3. **HUD drawing over the scene.** RD-01, RD-02, RD-04, RD-05 and RD-06 share one composite pass and should be done together.
4. **Mouse picking.** IF-06 and IF-07 belong with RD-03, and GS-02 and GS-03 touch the same code.
5. **Text fields that the timeline replaces.** SR-12 may make the stretched text repair unnecessary.
6. **Hidden clips.** SR-02 and SR-07 may also save processor time, which should be measured.
7. **Sizes of clips with hidden children.** GS-08 is a small change, but every window needs a visual check afterwards.
8. **Inline pictures in text.** TF-01 is the largest of the high findings.

### Corrections to earlier documents

- [FLASH-HUD-CENSUS.md](FLASH-HUD-CENSUS.md) says that empty currency and mission item lists cause the stack underflow warnings. The bytecode does not support that. The warning comes from compiled class setup code and is harmless.
- The same document explains stretched tab text by late binding during loading. The movies correct their own text, and SR-12 is the more likely cause.
- `third_party/ruffle/README.md` is out of date on some switch names and on blank strings, and it leaves out many patches.
- The comment on the holocom button repair blames Scaleform. A load order fix from December 15, 2026 probably removed the real cause.

## High findings

### RD-15 Whole pictures that are never drawn

- **Game:** A shape can fill itself with a whole outside picture (tag 1009) or with a cut from one (tag 1008).
- **OpenHero:** The converter builds bitmaps only for the cuts and drops the whole pictures (`crates/flash_hud/src/convert.rs`, the arms for tags 1008 and 1009). A shape that uses a whole picture has no bitmap and is not drawn.
- **Where:** 41 pictures in 18 movies. Five of them are missing from the game's own files, so 36 can be repaired. They include icon slot art, the character sheet header, four galaxy map pictures, the scoreboard tabs and banners, the tutorial window and button icons. The full list is in Appendix A.
- **Effect:** The art is missing, with no placeholder.
- **Reachable today:** Yes, in part. The world map, icon slots and shared button icons still run as movies. The character sheet header and the scoreboard do not appear in play.
- **Fix:** Small. Write a bitmap for every whole picture that no cut uses.
- **Status:** Fixed in the converter with the Bevy galaxy map. Tag 1009 has two kinds. Kind 9 is a sheet for tag 1008 to cut from, and kind 0 is a single picture that is a character itself. The two kinds of number are counted separately, so a sheet and a single picture can share one. Across 448 movies there are 3,283 sheets and 47 single pictures. The same fix corrects 15 cuts in four movies that came from the wrong picture.
- **Certainty:** Confirmed on both sides.
- **Check:** Open the galaxy map and compare its art with the game. The scoreboard art can be checked only when OpenHero has a scoreboard.

### RD-01 Additive art over the scene

- **Game:** Art with the `add` blend mode adds its light to the 3D scene and leaves the coverage of the interface unchanged.
- **OpenHero:** Only character select and character creation do this (`add_keeps_alpha` in `crates/flash_hud/src/front_end.rs`). In the HUD and the nameplates, additive art also adds coverage, and the composite then dims the scene behind it.
- **Where:** 2,347 placements in 212 movies, and the map's own script.
- **Effect:** Glows, highlights and cooldown flashes look like translucent overlays and are duller than in the game.
- **Reachable today:** Yes. It affects the HUD itself.
- **Fix:** Small to medium. Turn the setting on for every SWTOR movie. The bitmap shader and the colour matrix shader must also handle pixels that have colour but no alpha.
- **Certainty:** Confirmed on both sides by reading.
- **Check:** Compare a glowing HUD button in a bright area with a screenshot of the game.

### RD-02 Colour space of the HUD over the scene

- **Game:** The interface blends stored colour values straight onto the finished picture.
- **OpenHero:** The HUD texture is read through an sRGB view and blended in linear light (`crates/flash_hud/src/gpu_blit.rs`, `crates/openhero/src/flash/premultiplied_hud.wgsl`).
- **Where:** Every translucent HUD and nameplate pixel over the 3D scene.
- **Effect:** A half-transparent black panel over white gives about 188 of 255 in OpenHero and 128 in the game. Dark panels are too see-through, and soft edges and shadows are weaker.
- **Reachable today:** Yes. It affects the HUD itself.
- **Fix:** Medium. Blend the HUD over the scene in sRGB space.
- **Certainty:** Confirmed on both sides by reading. One doubt remains, because the states inside the game's compiled effect files were not decoded.
- **Check:** Open a translucent window in front of the sky and compare pixel values with a game screenshot.

### TF-01 Inline pictures in text

- **Game:** An `<img>` tag in text takes up room in the line and draws a picture. It accepts the attributes `src`, `width`, `height`, `hspace`, `vspace`, `id` and `align`.
- **OpenHero:** The tag is read and then ignored. No room is reserved and nothing is drawn (`third_party/ruffle/core/src/html/text_format.rs`, `layout.rs`).
- **Where:** 542 markup strings in the eight main movies. Most come from one shared table of symbols in the HUD. Others are in vendor prices, galaxy map entries, dialogs, companion text, the conversation wheel, item tooltips, achievements and guild perks.
- **Effect:** Light side and dark side symbols, ability icons, currency pictures and mouse button hints are missing from text.
- **Reachable today:** Yes, in tooltips, the galaxy map and dialogs that still run as movies.
- **Fix:** Large.
- **Certainty:** Confirmed on both sides.
- **Check:** Open a tooltip that shows a light side or dark side reward.

### IF-06 Clips that should let the mouse through

- **Game:** A clip with `hitTestDisable` set is skipped by normal mouse picking and by `hitTest`.
- **OpenHero:** Only `Mouse.getTopMostEntity` reads the property. Normal picking ignores it (`movie_clip.rs`, `edit_text.rs`, `player.rs`).
- **Where:** 627 places in 23 movies, including click-through chat, map art, choice buttons and overlays.
- **Effect:** A clip that should pass the mouse through can take the click. A click-through chat window can block clicks on the world.
- **Reachable today:** Yes, in the HUD and the map. Whether a player can turn on click-through chat was not found.
- **Fix:** Medium.
- **Certainty:** Confirmed on both sides.
- **Check:** Turn on click-through chat and click a target behind the chat window.

### HB-01 Result of the interface profile check

- **Game:** `_root.profileExist` returns a number. 1 means a shipped profile, 2 means the player's own profile and 6 means that no profile was found.
- **OpenHero:** The function returns true or false (`crates/flash_hud/src/bridge.rs`). ActionScript treats true as equal to 1.
- **Where:** `GUIProfileManager.saveProfile` in the HUD.
- **Effect:** Saving over your own interface profile should be refused, as if it were a shipped one. After changes to a shipped profile, the movie also looks for a free name until the answer is 6. That answer never comes, so the changes are probably saved under the wrong name (inferred).
- **Reachable today:** Yes, in the interface editor.
- **Fix:** Small.
- **Certainty:** Confirmed on both sides, including the comparison in the movie.
- **Check:** Save a new interface profile, then save it again under the same name.

### GS-08 Measured size of clips with hidden children

- **Game:** `_width`, `_height` and `getBounds` leave out children that are hidden.
- **OpenHero:** Hidden children are counted, except in character select and in three named reward clips (`measures_visible_only` in `third_party/ruffle/core/src/config.rs`, set in `crates/flash_hud/src/front_end.rs`).
- **Where:** Every script that reads or sets the size of a clip with hidden children. These places were not counted.
- **Effect:** Backgrounds, tooltips, lists and scroll areas can be sized for content that the player cannot see.
- **Reachable today:** Yes, in every window that still runs as a movie.
- **Fix:** Small in code, because the rule already exists and only has to apply to every clip. Every window then needs a visual check, because current repairs may depend on the old sizes.
- **Certainty:** Confirmed on both sides by reading. The two exceptions show that this difference was already met twice.
- **Check:** Turn the rule on everywhere and compare tooltips and windows with the game.

## Medium findings

### TF-02 Caret position property

- **Game:** `TextField.caretIndex` gives the position of the text caret.
- **OpenHero:** ActionScript 2 text fields have no such property. The number boxes compute a new caret position from it, and our copy turns the result into 0.
- **Where:** Number boxes in the auction house, the mail window, secure trade, stack splitting and character creation.
- **Effect:** The caret should jump to the start after each key, so typing "12" would give "21". This was read from the script and has not been tried.
- **Reachable today:** Only in the mail window. OpenHero refuses every letter that a player sends, so the effect is small today.
- **Fix:** Small (`third_party/ruffle/core/src/avm1/globals/text_field.rs`).
- **Certainty:** The missing property is confirmed. The visible effect is inferred.
- **Check:** Type "1234" into the credits field of the mail window.

### TF-03 Line count property

- **Game:** `TextField.numLines` gives the number of laid-out lines.
- **OpenHero:** The property does not exist for ActionScript 2.
- **Where:** Tooltip headers, comlink messages, popups, text scroll bars, Cartel pack items and two character creation lists.
- **Effect:** A comlink message background stays one line high. Popup layouts, and tooltip titles of two or more lines, take the wrong branch. Two lists in the character creator do not shrink their text.
- **Reachable today:** Yes, in tooltips and popups. The character creator is drawn by OpenHero itself.
- **Fix:** Small (`text_field.rs`, `edit_text.rs`).
- **Certainty:** The missing property is confirmed. The visible effects are inferred from the script.
- **Check:** Receive a comlink message that wraps to two lines.

### IF-12 Shift and Ctrl outside text boxes

- **Game:** The client sends every key press and release to the movie, so `Key.isDown` always knows about Shift and Ctrl.
- **OpenHero:** These keys are forwarded only while the player types, or while the preferences or a custom window is open (`crates/openhero/src/flash/input.rs`, `forward_keyboard`).
- **Where:** 28 or more classes test these keys on a click. They cover items, missions, achievements, map icons, vendors, banks, trade, guild bank, outfitter, currency and multi-select lists.
- **Effect:** Shift-click and Ctrl-click act as plain clicks. Multi-select and the Shift actions of the mission list should not work. Linking and previewing an item also need work in the host, which does not answer those commands yet.
- **Reachable today:** Yes, in the Mission Log, the maps and crew skills. The inventory, vendor and abilities windows are drawn by OpenHero itself.
- **Fix:** Small. Forward Shift and Ctrl at all times.
- **Certainty:** Confirmed on both sides by reading.
- **Check:** Shift-click a mission in the Mission Log with the chat box closed.

### IF-13 New lines in text boxes

- **Game:** Enter adds a new line in a multiline text box.
- **OpenHero:** The host drops the Enter character, and it removes the text focus when Enter is released (`input.rs`, `crates/flash_hud/src/thread.rs`). Ruffle has no command that moves the caret up or down a line.
- **Where:** The mail body, and dialogs that ask for several lines.
- **Effect:** A player cannot write a mail with more than one paragraph.
- **Reachable today:** Yes, but OpenHero refuses every letter that a player sends.
- **Fix:** Medium.
- **Certainty:** Confirmed on both sides. The mail body carries the multiline flag.
- **Check:** Write a mail and press Enter in the body.

### SR-12 and TF-16 Replaced text fields and buttons

- **Game:** A script's reference to a text field or a button also stores its name path. When the timeline replaces the object, the script reaches the new one.
- **OpenHero:** Only movie clips work this way (`avm1/object_reference.rs`). A reference to a text field stays tied to the removed one.
- **Where:** The `Constraints` class of CLIK, which corrects the text of every stretched button. 214 of 414 symbols with a child named `textField` place it more than once.
- **Effect:** Labels stay stretched after a button changes state. `fix_stretched_edit_texts` hides this by guessing.
- **Reachable today:** Yes. It affects buttons in every window that still runs as a movie.
- **Fix:** Medium. The repair may then be removable.
- **Certainty:** The two reference rules are confirmed. That this causes the stretched tabs is inferred.
- **Check:** Turn the repair off, hover a tab, and see whether only the changed state is stretched.

### SR-01 and IF-01 Controller and focus group queries

- **Game:** `System.capabilities.numControllers`, `Selection.numFocusGroups`, `getFocusBitmask`, `getControllerMaskByFocusGroup` and `getControllerFocusGroup` return real values.
- **OpenHero:** None of them exists, so the CLIK loops over controllers run zero times.
- **Where:** 40 movies. Clicking a text box still works. A field that a script focuses does not take the keyboard. The two found are the split stack amount and the auction buyout price.
- **Effect:** The player must click those fields first. Until then, digits may trigger keybinds (inferred).
- **Reachable today:** Not known. No use was found in a window that a player can open today.
- **Fix:** Small. All five must be added together, and the loading of components must be tested afterwards, because the loops will then run.
- **Certainty:** Confirmed for the missing members. The meaning of the bit masks comes from Autodesk's documentation.
- **Check:** Open the split stack box and type a digit without clicking.

### SR-02 Hidden clips that keep running

- **Game:** The movies set `_global.noInvisibleAdvance`, which stops the timeline and `onEnterFrame` of hidden clips.
- **OpenHero:** The name is unknown, and hidden clips keep running.
- **Where:** The eight main movies set it for everything they load.
- **Effect:** Hidden animations are at a different frame when they reappear, and their scripts run without need. This also costs processor time.
- **Reachable today:** Yes. It affects the HUD itself.
- **Fix:** Medium.
- **Certainty:** Confirmed on both sides. The cost was not measured.
- **Check:** Hide a window with a looping animation, show it again and compare it with the game.

### SR-03 One script error that stops every script

- **Game:** At a call depth of 255 the game skips the call and keeps running. No rule was found that stops a whole movie after a timeout or bad bytecode.
- **OpenHero:** Too much recursion, a script timeout or bad bytecode stops all ActionScript 2 code in that player for good (`avm1/runtime.rs`).
- **Where:** Every ActionScript 2 movie. No movie is known to reach a limit today.
- **Effect:** One faulty handler freezes the whole interface.
- **Reachable today:** Yes, but no movie is known to reach a limit.
- **Fix:** Small. Give up the current action only.
- **Certainty:** The recursion rule is confirmed on both sides. The game's behaviour after a timeout or bad bytecode is inferred.
- **Check:** Search the HUD log for the halt message after a long session.

### SR-09 Order of `onLoad` and frame scripts

- **Game:** A script `onLoad` runs after all frame scripts of the same pass.
- **OpenHero:** It is queued before the clip's first frame script (`display_object/movie_clip.rs`, `run_frame_avm1`).
- **Where:** `onLoad` is assigned 77 times in 40 movies, and CLIK components define it on their classes.
- **Effect:** A component can start before a frame script has set the values it reads. No broken window was traced to this.
- **Reachable today:** Yes, but no visible fault was traced to it.
- **Fix:** Medium.
- **Certainty:** Confirmed on both sides.
- **Check:** Trace one component that has both a frame script and an `onLoad`.

### SC-18 Hiding a clip with a value that is not true or false

- **Game:** Any value set to `_visible` is turned into true or false. `undefined` and `null` hide the clip.
- **OpenHero:** The value is turned into a number, and `undefined`, `null` and ordinary text change nothing (`avm1/object/stage_object.rs`, `set_visible`).
- **Where:** About 1,676 assignments take the value from a variable, a field or a call.
- **Effect:** Icons or badges can stay visible on list rows that should hide them. No single screen was traced.
- **Reachable today:** Yes, but no single screen was traced.
- **Fix:** Small.
- **Certainty:** Confirmed on both sides.
- **Check:** Log every value set to `_visible` that is neither a Boolean nor a number.

### TF-05 Automatic text shrinking and fitting

- **Game:** The whole text is scaled by one factor and is not wrapped again. It can shrink until its smallest line is 6 pixels high. `fit` can also enlarge text.
- **OpenHero:** The text shrinks in steps, wraps again at each step and stops at half size. `fit` behaves like `shrink`, and neither works with `autoSize` on (`display_object/edit_text.rs`).
- **Where:** Character select names, the welcome window, login rewards, tooltip titles and conversation text boxes.
- **Effect:** Long text breaks into other lines or stays clipped. Short text does not grow.
- **Reachable today:** Yes, in character select and conversations.
- **Fix:** Medium.
- **Certainty:** Confirmed on both sides.
- **Check:** Look at a long character name in character select.

### TF-06 Side effects of vertical auto size

- **Game:** `verticalAutoSize` changes only the vertical size and alignment.
- **OpenHero:** If `autoSize` is off, it also turns on word wrap and sets `autoSize` to `left` (`display_object/edit_text.rs`).
- **Where:** Button labels, tooltip bodies, window banners, the guild bank, the story window and conversation text boxes.
- **Effect:** A label that should stay on one line can wrap, and TF-05 stops working on it.
- **Reachable today:** Yes, in tooltips and window titles.
- **Fix:** Small.
- **Certainty:** Confirmed on both sides.
- **Check:** Look at long button labels.

### TF-17 Letter widths rounded to whole pixels

- **Game:** All text fields go through one layout path that keeps fractions of a pixel.
- **OpenHero:** Fields with font outlines off follow Flash Player's device text rules. Letter widths and spacing are rounded to whole pixels, and kerning is always on (`font/font_like.rs`, `edit_text.rs`).
- **Where:** 1,333 of 1,761 text fields.
- **Effect:** Line widths can differ by several pixels, so text can wrap in other places.
- **Reachable today:** Yes. It affects text in every movie.
- **Fix:** Medium.
- **Certainty:** Our side is confirmed. The game's side is inferred.
- **Check:** Compare where a long line wraps in the same window.

### IF-03 Roll over events on a focus change

- **Game:** The movies set `Selection.disableFocusRolloverEvent`, so a focus change sends no roll over or roll out.
- **OpenHero:** Every focus change sends them (`focus_tracker.rs`).
- **Where:** Every CLIK button that takes focus when pressed.
- **Effect:** A pressed button probably returns to its hover look, and the hover sound probably plays again.
- **Reachable today:** Yes. It affects buttons in every window that still runs as a movie.
- **Fix:** Small.
- **Certainty:** Our side is confirmed. The game's side comes from documentation, and the effect is inferred.
- **Check:** Hold the mouse button on a button and watch its picture and sound.

### GS-02 Rows with a roll over and inner buttons

- **Game:** A clip that has any button handler, including a roll over, takes the mouse from the buttons inside it.
- **OpenHero:** The inner buttons are tried first, unless the parent has a press or release handler (`display_object/movie_clip.rs`).
- **Where:** Every row or panel that has roll over handlers and inner buttons.
- **Effect:** The row's tooltip or highlight ends when the mouse reaches an inner button, and that button reacts where the game's does not.
- **Reachable today:** Yes, but no single row was traced.
- **Fix:** Small. Our rule was added for the preferences window, which OpenHero now draws itself, so the rule may no longer be needed.
- **Certainty:** Our side is confirmed. On the game's side, the list of handler names is partly inferred, and so is the fact that the rule applies to ActionScript 2 movies.
- **Check:** In the game, hover and click an inner button of a row that has its own roll over.

### GS-04 Order of minimap icons

- **Game:** `_root.updateIconsRound` also sorts the icons by distance and removes icons that no longer exist.
- **OpenHero:** The function never sorts them (`third_party/ruffle/core/src/external.rs`).
- **Where:** The minimap in the HUD.
- **Effect:** When more objectives are off the map than there are edge arrows, the arrows go to the first icons in the list and not to the nearest ones.
- **Reachable today:** Yes. The minimap is part of the HUD.
- **Fix:** Small.
- **Certainty:** Confirmed on both sides. No planet with that many icons was traced.
- **Check:** Compare the edge arrows on a planet with many objectives.

### GS-09 Frame numbers below 1

- **Game:** `gotoAndStop` and `gotoAndPlay` go to frame 1 when the argument is 0, negative, `undefined`, `null`, true or false.
- **OpenHero:** The call does nothing (`goto_frame` in `avm1/globals/movie_clip.rs`).
- **Where:** `gotoAndStop` is used 4,799 times. The calls that pass a data field or a host answer are the ones at risk, and they were not counted.
- **Effect:** An icon can keep the picture of its last state when the game would show the first one.
- **Reachable today:** Yes, but no single icon was traced.
- **Fix:** Small.
- **Certainty:** Confirmed on both sides.
- **Check:** Log every call whose argument is 0, `undefined` or `null`.

### RD-03 and IF-07 Tooltips, pop-ups and menus on top

- **Game:** A clip with `topmostLevel` set is drawn above everything else and is tested first for clicks.
- **OpenHero:** The property does nothing.
- **Where:** 48 places in the eight main movies, for tooltips, pop-ups and context menus.
- **Effect:** One of these can appear under another window, and the window behind can take its clicks.
- **Reachable today:** Yes, in tooltips and context menus.
- **Fix:** Medium. Drawing and picking should change together.
- **Certainty:** Confirmed on both sides. The effect is inferred, because many pop-ups already sit at a high depth.
- **Check:** Open a context menu that overlaps another window and click an entry in the overlap.

### IF-09 Mouse listener buttons and arguments

- **Game:** `Mouse` listeners receive every button, the target, the position and a double click flag.
- **OpenHero:** `onMouseDown` comes only for the left button, as button 0, and never as a double click. `onMouseUp` and `onMouseMove` have no arguments. The back button is never sent.
- **Where:** Collections, vendor rows, the drag manager, and about 11 other listeners.
- **Effect:** The middle and back buttons do not go back in Collections. A right click outside a pop-up may not close it (inferred).
- **Reachable today:** Yes, but the vendor and inventory windows are drawn by OpenHero itself.
- **Fix:** Medium.
- **Certainty:** Our side is confirmed. The numbering comes from documentation and does not fully agree with the movies' own constants.
- **Check:** Open a Collections page and press the middle button.

### IF-11 Right and middle button events

- **Game:** These buttons send `onPressAux`, `onReleaseAux`, `onReleaseOutsideAux`, `onDragOverAux` and `onDragOutAux`.
- **OpenHero:** The host sends only the first two, and only for the right button. The release goes to the clip under the mouse and not to the pressed clip (`external.rs`).
- **Where:** About 18 classes, including unit frames, loot, vendors, trainers, mail, maps and portraits.
- **Effect:** A button can stay in its pressed look when the mouse leaves it. A right release can act on the wrong clip.
- **Reachable today:** Yes, in unit frames, loot, mail and the maps.
- **Fix:** Medium.
- **Certainty:** Our side is confirmed. The game's side comes from documentation and the handler names.
- **Check:** Press the right button on a loot item, move off it and release.

### RD-04 Multiply art over the scene

- **Game:** Multiply art darkens whatever is behind it, including the 3D scene.
- **OpenHero:** Over a transparent part of the HUD, the art is painted normally.
- **Where:** 82 placements in 46 movies, and the map's own script. The full list is in the appendix.
- **Effect:** Shading appears as a grey or opaque layer.
- **Reachable today:** Yes, in the chat options and the map.
- **Fix:** Medium. It can share the pass from RD-02.
- **Certainty:** Confirmed on both sides.
- **Check:** Open the chat options over a bright background.

### RD-09 Portraits and previews with no picture

- **Game:** The engine supplies every live picture whose name begins with `rtt_`.
- **OpenHero:** The host never names these eight: `rtt_uifocustarget`, `rtt_uitargetoftarget`, `rtt_tradepartner`, `rtt_t_<id>`, `rtt_scffhangar`, `rtt_scfftargetingcomputer`, `rtt_facialreconstruction` and `rtt_deco_preview_window_1_decos`.
- **Effect:** The focus target, target of target and trade partner portraits are empty. The general preview path may serve some of the others.
- **Reachable today:** Yes for the focus target and target of target. OpenHero has no trading between players and no Starfighter hangar.
- **Fix:** Medium (`crates/openhero/src/flash/portraits.rs`).
- **Certainty:** Confirmed for the names.
- **Check:** Set a focus target and look at its frame.

### RD-10 Scrolling text in conversations

- **Game:** The text lies tilted in 3D and scrolls away, using `_xrotation` and `_matrix3d`.
- **OpenHero:** Both properties are missing, and the host never starts the scrolling text.
- **Where:** 9 of 10,801 conversations. They are probably the opening crawls of story chapters.
- **Effect:** The crawl does not appear.
- **Reachable today:** Yes, in those 9 conversations.
- **Fix:** Medium to large. It needs the host event and the 3D properties.
- **Certainty:** Confirmed for the movie and our code.
- **Check:** Start a story chapter that opens with a crawl.

### RD-16 Nameplate distance and size

- **Game:** By default, a nameplate shows from 0.5 to 50 metres. Its size falls evenly from about 99% close up to 40% at 42 metres, and stays there. The game measures depth along the camera's view.
- **OpenHero:** Nameplates show up to 60 metres, and the size falls from 100% at 5 metres to 55% at 60 metres (`crates/flash_hud/src/nameplates.rs`). The three scale settings are read in other units than the game's.
- **Effect:** At 42 metres, the game draws a nameplate at 40% and OpenHero at about 70%.
- **Reachable today:** Yes.
- **Fix:** Small.
- **Certainty:** Confirmed on both sides.
- **Check:** Compare nameplates at about 10 and 40 metres.

### HB-02 Host functions of the nameplate movie

- **Game:** The nameplate movie gets the 13 standard `_root` functions and the `onCustomFunctionsReady` call.
- **OpenHero:** It gets only `setNameplatesScreenScale`.
- **Effect:** Timer text on a nameplate would be blank. Whether our nameplates ever show such a timer was not checked.
- **Reachable today:** Not known. It depends on whether a nameplate ever shows a timer.
- **Fix:** Small (`external.rs`, `nameplates.rs`).
- **Certainty:** The missing functions are confirmed. That the game treats this movie like the others is inferred.
- **Check:** Show a cast bar or a timed effect on a nameplate.

### HB-03 64-bit identifiers

- **Game:** Scaleform has a value type for 64-bit identifiers, which keeps them exact.
- **OpenHero:** Identifiers become ordinary numbers and lose their lowest digits above 2^53.
- **Where:** Map, mail, discipline, companion, alliance and dialog data. The discipline code already works around it by comparing rounded values.
- **Effect:** Two records whose numbers round to the same value could be confused.
- **Reachable today:** Yes, in the maps, mail and companions. The disciplines are drawn by OpenHero itself.
- **Fix:** Large.
- **Certainty:** Confirmed on both sides. No confusion was observed.
- **Check:** Open the world map and the mail window with many entries, and watch for one that selects its neighbour.

### HB-05 Game answers that arrive late

- **Game:** A handler can call back into the movie before `ExternalInterface.call` returns.
- **OpenHero:** Such calls arrive on a later step (`bridge.rs`, `thread.rs`).
- **Effect:** The drag icon arrives late, so the host holds mouse input for up to 400 ms when a drag begins. A script that reads the new value on its next line would see the old one, but no such script was found.
- **Reachable today:** Yes, when something is dragged in a movie window.
- **Fix:** Large.
- **Certainty:** Confirmed on both sides.
- **Check:** Log the order of calls for one window in both programs.

### HB-13 Forced repair of panel windows

- **OpenHero:** `reveal_loaded_panel_windows` connects the tabs, the close button and the drag area of panel windows by hand, and makes the windows visible.
- **Cause:** The two workers who studied it disagree. One suspected SR-09. The other traced the movie's code later. It concluded that the load order patch of 15 December 2026 already removed the cause, and that SR-08 and SR-09 play no part. The second view has better evidence, but nobody has tested it. The window visibility and World Map parts of the repair were not traced.
- **Effect:** The repair may be unnecessary, and it can hide other faults.
- **Reachable today:** Yes, in every panel that still runs as a movie.
- **Fix:** Test first, then remove what is not needed.
- **Check:** Turn the repair off and open the Mission Log, World Map, Codex and Guild windows.

### HB-14 The words "false" and "0" in text

- **Game:** Each query returns the type that the movie expects.
- **OpenHero:** Some fallback answers are `false` or 0 where the movie wants text (`crates/flash_hud/src/ext/gets_general.rs`).
- **Where:** 20 queries can read "false" and 6 return a number. The full lists are in the appendix.
- **Effect:** A guild name, a class name or a tooltip can read "false", and the guild message of the day can read "0". Which of these a player can reach was not traced.
- **Reachable today:** Yes for the guild window. The character sheet is drawn by OpenHero itself.
- **Fix:** Small. Answer with blank text.
- **Certainty:** Confirmed for the conversion.
- **Check:** Open the guild window.

### HB-19 Host repairs in place of player rules

- **OpenHero:** The host carries 20 repairs or workarounds. The table in the section "Repairs in our code" lists all of them with the rule that each one replaces.
- **Reachable today:** Yes.
- **Fix:** Large in total. Each repair can be tested alone.
- **Certainty:** The repairs are confirmed. Several of the rules they replace are inferred, and the table says which.
- **Check:** Turn one repair off at a time and open the window that it serves.

## Low findings

| ID | Finding | Difference from the game | Where it matters | Fix | Certainty |
| --- | --- | --- | --- | --- | --- |
| SR-04 | Locale sort option | `Array.LOCALE` is missing, so names sort by letter code. | 112 uses in the eight main movies. Accented names sort after "z". | Small | Confirmed. The exact collation is inferred. |
| SR-05 | Digits of printed numbers | The game prints up to 14 significant digits. Ours prints 15. | Any unrounded fraction. No screen was found. | Small | Confirmed |
| SR-06 | Catching up after a stall | The game runs one frame per call. Ours can run up to 5. | Animations jump forward after a stall. | Small | Confirmed for the player. The host's part was not checked. |
| SR-07 | `noAdvance` on nameplates | The game freezes the clip's timeline. Ours ignores the property. | Nameplates | Small, with SR-02 | Confirmed. The effect is inferred. |
| SR-08 | Order of `onLoadInit` | The game sends it before `onLoadComplete`. Ours sends it at the end of the frame. | One handler was found, in `UIComponentFactory`. | Small | Confirmed |
| SR-10 | Symbol search of `attachMovie` | Ours also searches unrelated movies. The game does not. | No use was found. | Small. Log the fallback first. | Confirmed |
| SR-11 | Order of timers | The game runs timers before the frame. Ours runs them after it. | 141 timers in 32 movies. No visible effect is expected. | Small | Confirmed |
| SR-13 | `attachMovie` at a negative depth | The game accepts -16384 to -1. Ours refuses. | No use was found. | Small | Confirmed |
| TF-04 | `appendText` and `appendHtml` | Both methods are missing. | Linking an item into chat, which OpenHero does not start yet. | Small | Confirmed |
| TF-07 | Markup in translated plain text | The game reads every translated text as HTML. Ours shows tags as letters when the script sets `text`. | Translated strings that contain markup. They were not counted. | Small | Confirmed |
| TF-08 | Letter shapes fitted to pixels | The game can fit small letters to the pixel grid. Ours never does. | 266 of 1,761 fields ask for it. | Large | Partly confirmed |
| TF-09 | Artificial bold and italic | The game thickens or slants a font that lacks the style. Ours shows it plain. | Six font families have one style. No field asks for more in its own data. | Medium | Confirmed |
| TF-10 | `<hl>` link tag | The game asks the movie for the link text. Ours ignores the tag. | Four purchase links | Medium | Confirmed |
| TF-11 | Selection colours | `selectionBkgColor` and `selectionTextColor` are missing. | Input boxes | Small | Confirmed |
| TF-12 and RD-11 | Rotated text | Ours does not draw a device text field that is rotated or mirrored. | Two vertical "SUBSCRIBER" labels in the login rewards window. Rotation by script was not searched. | Small | Confirmed for the labels. The game's side comes from documentation. |
| TF-13 | Odd values of text sizing | The game ignores an unknown `textAutoSize` value. Ours turns shrinking off. `autoSize` and `verticalAlign` differ in similar ways. | Four places set `textAutoSize` to `center` or `right`. | Small | Confirmed |
| TF-14 | Default text shadow | The default blur and distance differ. | Fields that set only some shadow values. None was found. | Small | Inferred |
| TF-15 | Fractions in text size | The game's `textWidth` and `textHeight` can have a fraction. Ours cuts it off. | Backgrounds can be 1 pixel smaller. | Small | Confirmed |
| TF-18 | Letters that a font lacks | The game keeps a width for the letter and probably draws a box. Ours drops it. | Names in other scripts | Small | Partly inferred |
| TF-19 | Fonts stored in a movie | Ours skips a movie's own font for fields with outlines off. | Three fields | Small | The game's side is inferred. |
| TF-20 | End of scrolling in input boxes | The game adds 60 pixels. Ours adds a quarter of the box width. | Long lines in input boxes | Small | Confirmed |
| TF-21 | Broken markup | Ours blanks the whole text when an attribute has no quotes. | No use was found in the scripts. | Small | The game's side is not confirmed. |
| IF-02 | Arrow key navigation | `Selection.findFocus` and `captureFocus` are missing. | Moving between buttons with the arrow keys | Medium | Confirmed |
| IF-04 | Tab outside text boxes | The movies turn Tab navigation off with `disableFocusKeys`. Ours ignores that. | Tab may select a button. | Small | The game's side comes from documentation. |
| IF-08 | Arguments of `getTopMostEntity` | Ours ignores them. | The two callers pass none. | Small | Confirmed |
| IF-14 | Selecting text with keys | The host does not send Shift or Ctrl with the arrow keys, Backspace or Delete. | Every input box | Small | The game's side is inferred. |
| IF-15 | Controller number in events | Focus and key events lack it. | No effect, because the scripts accept a missing value. | Small | Confirmed |
| IF-17 | Scroll wheel units | The game sends wheel notches. Ours does not check whether the value is in lines or pixels. | Touchpads may scroll too fast. | Small | Inferred |
| RD-05 | Subtract art over the scene | Ours darkens the scene and does not subtract the colour. | 28 placements in 10 movies | Medium, with RD-04 | Confirmed |
| RD-06 | Darken and Lighten over the scene | Ours paints the art normally. | 14 placements in 3 movies | Medium, with RD-04 | Confirmed |
| RD-07 | Five blend modes the game does not draw | The game draws Screen, Overlay, HardLight, Difference and Invert as Normal. Ours uses the real formulas. | 61 placements | Small | Confirmed |
| RD-08 | Blending of whole clips | The game blends each shape. Ours blends the finished clip once. | Glows made of several shapes are dimmer. | Large | Confirmed |
| RD-12 | `scale9Grid` on rotated and nested clips | The game slices them. Ours does not. | 15 movies, including the legacy family tree | Medium | The game's side comes from documentation. |
| RD-13 | Lines that keep their width | Ours ignores the flags. | 28 line styles in 10 movies | Medium | The game's side is inferred. |
| RD-14 | Smoothness of curves | Ours does not refine morph shapes and script drawings when they are enlarged. | 91 morph shapes in 9 movies, and radial sweeps | Small | The game's side comes from documentation. |
| RD-17 | Pictures reduced to a smaller size | Ours shrinks a picture to its declared size. The game keeps the detail. | 23 pictures in 15 movies | Medium | Confirmed for the files |
| RD-18 | Blur sizes | The game rounds them down to whole pixels. Ours keeps fractions. | 861 blurs, 70 glows and 60 shadows | Small | Confirmed |
| RD-19 | `scale9Grid` on bitmaps | The game slices attached bitmaps and not bitmap fills. Ours does the reverse. | Resizable window frames | Medium | Inferred. Compare before changing anything. |
| RD-20 | `scaleform.gfx` calls | Our ActionScript 3 player has no such package, so the calls do nothing. | The sniper zoom text, which OpenHero does not load | Medium | Confirmed |
| HB-04 | Early values | The game keeps a value until its target exists. Ours drops it. | Three host writes. No failure was found. | Medium | Confirmed |
| HB-06 | Results of profile functions | Some result numbers differ, and changes apply one step later. | Interface profiles | Small | Confirmed |
| HB-07 | Hyperlink decoders | Ours always returns text. The format decoder should return a list. | None until TF-10 is fixed | Medium | Inferred |
| HB-08 | Missing `img://` pictures | The game makes an empty picture of the requested size. Ours returns nothing. | 195 `loadBitmap` sites | Small | Inferred |
| HB-09 | Capital letters in `loc:` keys | The game accepts `:U` and `:L`. Ours accepts only small letters. | No use was found. | Small | Confirmed |
| HB-10 | Full command queue | Ours drops commands without a log line. | After a long stall | Small | Confirmed. Whether the queue ever fills is unknown. |
| HB-11 | The four ActionScript 3 movies | OpenHero never loads them. | Space combat, which OpenHero does not have | Large | Confirmed |
| HB-12 | Other `fscommand` messages | Ours collects them and nothing reads them. | Context menus described in XML | Small | Confirmed |
| HB-15 | Season query | An empty list counts as true. | The daily bonus on the experience bar | Small | Confirmed |
| HB-16 | Numbers answered with lists or blanks | They become "NaN". | 7 queries answer with blank text and 11 with a list | Small | Confirmed |
| HB-17 | Queries with no answer | They read "undefined". | 25 queries, including dates in the HUD | Medium | Confirmed |
| HB-18 | `false` in place of a list or object | Loops run zero times. | 17 queries, and more whose type was not checked | Small | Confirmed |
| SC-02 | `parseInt` with a leading zero | The game reads "09" as octal and returns 0. Ours returns 9. | Colour text boxes | Small | Confirmed |
| SC-03 | Adding 1 to text | The game turns "5" into "51". Ours gives 6. | No use was found. | Small | Confirmed |
| SC-04 | Numeric sort of number texts | The game compares "10" and "9" as numbers. Ours compares them as text. | Depends on our data | Small | Confirmed |
| SC-05 | Fractional sort results | The game treats 0.5 as equal. | No use was found. | Small | Confirmed |
| SC-06 | Field lookup in `sortOn` | Ours reads only an object's own stored fields. | No use was found. | Small | Partly inferred |
| SC-07 | `substr` with a negative length | The game returns blank text. Ours does not. | No use was found. | Small | Confirmed |
| SC-08 | Other unusual text arguments | Seven cases of `substring`, `slice`, `charAt`, `charCodeAt`, `split` and `fromCharCode` differ. | No use was found. | Small | Confirmed |
| SC-09 | Unusual list arguments | `splice` and `slice` differ for negative or undefined arguments. | No use was found. | Small | Confirmed |
| SC-10 | Order of `for..in` loops | The two players visit names in different orders. | 1,703 loops. No visible effect was found. | Medium | Confirmed in part |
| SC-11 | Removed clips in a condition | The game treats the reference as false. Ours treats it as true. | No site was traced. | Medium | Confirmed |
| SC-12 | Fractional list positions | The game reads position 1.5 as 1. | No use was found. | Small | Confirmed |
| SC-13 | Comparisons with NaN | The game treats NaN as equal to NaN. | No use was found. | Small | Partly inferred |
| SC-14 | Fractional frame numbers | The game goes to frame 2 for 2.5. Ours does nothing. | No use was found. | Small | Confirmed |
| SC-15 | Adding a listener twice | The game keeps its place in the order. Ours moves it to the end. | No use was found. | Small | Confirmed |
| SC-16 | Extra time in `getTimer` | Ours adds 1 ms on some calls, and the time adds up. | Timers in busy movies | Small | The game's side is inferred. |
| SC-17 | Rare number conversions | "-" and "+" become 0 in the game, and division by negative zero differs. | No use was found. | Small | Confirmed |
| SC-19 | XML text output | The game does not escape special letters. Ours does. | One window whose answer nothing reads yet | Small | Confirmed |
| SC-20 | Malformed XML | The game rejects input that ours accepts. | No malformed input was found. | None needed | Partly inferred |
| SC-21 | Spaces and line ends in XML | `ignoreWhite`, CDATA and Windows line ends are handled differently. | None found | Small | Confirmed in part |
| SC-22 | `Point.normalize` of a zero point | The game gives NaN. Ours leaves the point alone. | None found | None advised | Confirmed |
| SC-23 | `Number.MIN_VALUE` | The two values differ. | No effect | Small | Confirmed |
| SC-24 | Capital letters in rare scripts | The two tables differ only above U+0195. | None in English, French or German | None needed | Confirmed |
| GS-01 | Unusual values of display properties | `enabled = undefined` disables a button in the game and not in ours. `blendMode` and infinite numbers differ slightly. | Buttons whose state comes from missing data. The places were not counted. | Small | Confirmed |
| GS-03 | Buttons inside a disabled clip | The game still lets the inner buttons take the mouse. Ours does not. | Containers with `enabled` set to false. They were not counted. | Small | Confirmed |
| GS-05 | `loc:` keys inside text tokens | The game translates them. Ours prints them. | Sentences built with `localizeStringWithTokens`. None was traced. | Small | Confirmed |
| GS-06 | Grammar tags in translated text | Ours handles only numbered tags, such as `<<1>>` and `<<1[a/b]>>`. | Whether the game's strings use other tags is not known. | Medium | Our side is confirmed. |
| GS-07 | Moment of unloading | The game unloads a clip later in the frame. Ours unloads it at once. | 31 `unloadMovie` and 54 `unloadClip` uses. None was traced to a fault. | Medium | Partly inferred |
| GS-10 | `getBounds` of empty clips | An empty clip gives its own position in the game and a huge number in ours. A missing target gives zeros in the game and `undefined` in ours. | 5 uses of `getBounds` | Small | Partly inferred |
| GS-11 | Fractions in `createTextField` | Ours cuts position and size to whole pixels. | 17 uses. A field can be up to 1 pixel off. | Small | Confirmed |
| GS-12 | Rare cases of four built-ins | `localToGlobal`, `globalToLocal`, `tabIndex` and the conversion of text to numbers differ slightly. | No use was found. | None advised | Partly inferred |
| IF-05 | Text selected when a box takes focus | A field with `noAutoSelection` keeps its text unselected in the game. Ours selects it, but the two text box classes of the movies set the caret themselves straight afterwards. | 122 places in 30 movies. No visible effect is expected. | Small | Our side is confirmed. |
| IF-10 | Extra arguments of button events | The game sends the mouse number and the button number. Ours sends nothing. | Dragging a weapon appearance in the outfit panel, which is part of the character sheet movie. OpenHero draws that window itself. | Small | Confirmed |
| SC-01 | Order of equal rows in sorted lists | The game keeps the order of equal entries in lists of nine or fewer. Ours can swap them, and a descending sort reverses the list. | 248 `sort` and 155 `sortOn` uses. The clearest case, the Abilities window, is now drawn by OpenHero. | Small to medium | Confirmed |

## Repairs in our code

These are the places where OpenHero works around a player rule or a missing behaviour. "None" means that the repair serves OpenHero itself and does not stand in for a Scaleform rule.

| Repair | Rule that it replaces |
| --- | --- |
| Mouse input is held for up to 400 ms when a drag begins. | The game answers inside the call (HB-05). |
| The host calls `onPressAux` and `onReleaseAux` for the right button. | The player sends these events itself (IF-11). |
| The host finishes a drop on an outfit slot. | Unknown. The cause was not found. |
| Holocom buttons get `onRelease`. | Probably none any more, since the load order fix of December 15, 2026. Untested. |
| Panel windows are filled and made visible. | Probably none any more (HB-13). Untested. |
| The drag handle and close button of other panels are connected by hand. | Probably the same cause as HB-13. |
| Stretched tab text is corrected. | References to replaced text fields (SR-12). |
| The panel and text repairs run for 4 seconds. | Follows from the repairs above. |
| The mission log and the world map open and close once at start-up. | None. It hides our loading time. |
| Commands wait for five settled frames. | The game applies the profile right after start-up (inferred). |
| The mission tracker's list is updated after it wakes. | Unknown. |
| Default interface options are sent. | The game sends the player's settings. |
| Movable windows are switched on. | None. It is OpenHero's choice. |
| Empty party frames are hidden. | The server's group event (inferred). |
| The current profile name is written into the movie. | The movie's own profile event (inferred). |
| The reply wheel is hidden or shown. | None. |
| Death window buttons are sent every 0.25 seconds. | The movie may not be loaded at the first send. |
| Inventory tabs are sent again after 0.4 seconds. | Data sent before a panel exists is lost. The game's way around this was not found. |
| Mail answers are set again every second. | None. Our host clears them when the main movie changes. |
| A spent currency row is sent again. | None. It is the movie's own behaviour. |

Some behaviours of our copy have no known counterpart in Scaleform:

- HUD edges are smoothed with four samples. The game appears to leave them unsmoothed (inferred).
- Mask edges are smoothed. Scaleform's are not.
- Enlarged `img://` pictures are drawn from a more detailed copy.
- Clips with filters are moved to whole pixels. Scaleform's rule was not found.
- The operating system's scale factor changes `Stage.width`. The game is inferred to use raw pixels.
- Input fields with `autoSize` get 2.5 extra pixels for the caret.
- `SWTOREuro` replaces every missing font. What the game shows was not found.
- The alpha of a text field's own colour applies to the whole field. Scaleform keeps alpha in each text format.
- Roll over and drag events are held back during `startDrag`. Scaleform's rule was not found.
- Pressing Enter or Escape in a text box removes its focus.
- `setVarAndCache` also accepts text and true or false. The game sets only numbers itself.
- The HUD stops while a full screen OpenHero view is open.
- The switch `gfxExtensions` is ignored, so the text extensions always work. 29 movies use them without setting the switch, but they load into movies that set it (inferred), so nothing changes.
- Our copy has a `Sound` class, and Scaleform has none here. No movie uses it.

## Status of the older reliability audit

[FLASH-RUFFLE-RELIABILITY-AND-OPTIMIZATION-AUDIT.md](FLASH-RUFFLE-RELIABILITY-AND-OPTIMIZATION-AUDIT.md) lists findings that begin with FA. The sweep checked those that describe a difference from Scaleform by reading the current code.

- **Fixed:** FA-01, FA-02, FA-03, FA-05, FA-09, FA-10, FA-11, FA-16, FA-18, FA-20, FA-26, FA-42, FA-44 and FA-45.
- **Open or partly fixed:** FA-22 (picture formats, which no movie needs), FA-35 (keyboard forwarding, now IF-12) and FA-43 (the stretched text repair).
- **Replaced by findings here:** FA-12 by HB-10 and HB-02, FA-17 by SR-10, FA-32 by HB-13 and HB-19, and FA-38 by HB-02 and HB-11.
- **Not a difference from Scaleform, and not checked:** FA-06, FA-07, FA-08, FA-13, FA-14, FA-15, FA-19, FA-21, FA-23, FA-24, FA-25, FA-27 to FA-31, FA-33, FA-34, FA-36, FA-37 and FA-39 to FA-41.
- **False positive:** FA-04, as the older audit already says.

## What is still unknown

The points below were looked for and not settled. Most need the running game.

**Drawing and text**

- How Scaleform moves text and pictures to whole pixels.
- Whether blur sizes grow with the size of a clip.
- Whether the game's compiled effect files change the colour space states (RD-02).
- What the game shows for a letter or a whole font that is missing.
- The transparency of live portraits and previews.
- The colours and movement of the game's combat text, which come from game scripts.
- How the four ActionScript 3 movies look, because OpenHero loads none of them.
- Which 9 conversations have scrolling text.

**Input**

- The button numbers that `Mouse` listeners receive. The documentation and the movies mostly agree (IF-09), but the client was not read.
- The focus rules when a text field is replaced, or when the player clicks outside it.
- Why the drop on an outfit slot needs our repair.

**Scripts and loading**

- Whether the panel window and holocom repairs are still needed.
- What the game does after a script timeout or bad bytecode (SR-03).
- The states of old style buttons (`DefineButton2`) and the member `__proto__`, which were not compared.
- The exact order of names in `for..in` loops.
- The exact moment of `onUnload` within a frame.
- The rule for text such as `_level0.a` in a variable name.

**Host**

- The types of the answers that the main program supplies itself, and of the items inside lists.
- Which of the queries in Appendix C a player can reach.
- Whether the game pauses or skips hidden windows.
- Which grammar tags the game's translated text uses.
- The order of the five values in one wedge of the conversation wheel.
- Most of the main program's Flash code was searched by keyword and not read line by line. A repair without a comment could be missing from the list above.
- Whether a player can turn on click-through chat in OpenHero (IF-06).

## Appendix A Whole pictures that are never drawn

This is the complete list for RD-15. Names that begin with `#` are numbers of shapes without a name.

Each line gives the movie, the file, the image id and declared size, the shapes filled with it and the named symbols above them. `root` means the movie's own timeline.

- `bwaui_slot`: `bwa_uitexture_106.dds` (image 83, 54 by 54), shape #84, under `ConversionEffectIconButton`, `ConversionIconButton`, `ConversionIconButtonSelectedPress`, `IconSlot`, `IconSlotGoldFrame`
- `bwaui_gmpoi_test`: `bwa_uitexture_95.dds` (image 84, 512 by 512), shape #85, under `root`
- `bwaui_library_components`: `bwa_uitexture_75.dds` (image 90, 39 by 39), shape #91, #410, under `icon`, `icon_shared_dontcompile`, `smallButtonIcon_shared-dont-compile`, `smallButtonIcon_shared-dont-compileV3`
- `bwaui_library_components`: `bwa_uitexture_77.dds` (image 92, 19 by 19), shape #93, #411, under `icon`, `icon_shared_dontcompile`, `smallButtonIcon_shared-dont-compile`, `smallButtonIcon_shared-dont-compileV3`
- `bwaui_library_components`: `bwa_uitexture_76.dds` (image 94, 19 by 19), shape #95, #412, under `icon`, `icon_shared_dontcompile`, `smallButtonIcon_shared-dont-compile`, `smallButtonIcon_shared-dont-compileV3`
- `bwaui_tutorial_window`: `bwa_uitexture_149.dds` (image 5, 143 by 792), shape #6, under `root`
- `bwaui_conquest_popup_window`: `bwa_uitexture_93.dds` (image 34, 128 by 12), shape #35, under `root`
- `bwaui_galaxymap`: `bwa_uitexture_95.dds` (image 14, 512 by 512), shape #15, under `root`
- `bwaui_galaxymap`: `bwa_uitexture_97.dds` (image 136, 256 by 256), shape #137, under `root`
- `bwaui_galaxymap`: `bwa_uitexture_98.dds` (image 138, 256 by 256), shape #139, under `root`
- `bwaui_galaxymap`: `bwa_uitexture_99.dds` (image 140, 256 by 256), shape #141, under `root`
- `bwaui_buttons`: `bwa_uitexture_75.dds` (image 955, 39 by 39), shape #956, under `icons`
- `bwaui_buttons`: `bwa_uitexture_77.dds` (image 957, 19 by 19), shape #958, under `icons`
- `bwaui_buttons`: `bwa_uitexture_76.dds` (image 959, 19 by 19), shape #960, under `icons`
- `bwaui_worldmap`: `bwa_uitexture_146.dds` (image 83, 54 by 54), shape #84, under `btn_mtxLegacyUpsell` This file is missing from the game, so it cannot be repaired.
- `bwaui_panel_companion`: `bwa_uitexture_128.dds` (image 69, 32 by 32), shape #70, under `bwaui_panel_companion`
- `bwaui_panel_scoreboard`: `bwa_uitexture_132.dds` (image 170, 30 by 34), shape #171, under `personalTab`
- `bwaui_panel_scoreboard`: `bwa_uitexture_133.dds` (image 215, 22 by 19), shape #216, under `bwaui_panel_scoreboard`, `personalTab`, `pvpObjective`
- `bwaui_panel_scoreboard`: `bwa_uitexture_134.dds` (image 219, 155 by 42), shape #220, under `personalTab`, `pvpObjective`
- `bwaui_panel_scoreboard`: `bwa_uitexture_135.dds` (image 223, 77 by 199), shape #224, under `listArenaTab`, `listWZTab`
- `bwaui_panel_scoreboard`: `bwa_uitexture_136.dds` (image 226, 30 by 36), shape #227, under `listArenaTab`, `listWZTab`, `seasonsTab`
- `bwaui_panel_scoreboard`: `bwa_uitexture_137.dds` (image 270, 171 by 105), shape #271, under `pvpObjective`
- `bwaui_panel_scoreboard`: `bwa_uitexture_138.dds` (image 277, 77 by 199), shape #278, under `seasonsTab`
- `bwaui_panel_scoreboard`: `bwa_uitexture_139.dds` (image 280, 52 by 20), shape #281, under `seasonsTab`
- `bwaui_panel_scoreboard`: `bwa_uitexture_140.dds` (image 302, 32 by 67), shape #303, under `bwaui_panel_scoreboard`
- `bwaui_panel_scoreboard`: `bwa_uitexture_141.dds` (image 305, 36 by 77), shape #306, under `bwaui_panel_scoreboard`
- `bwaui_panel_scoreboard`: `bwa_uitexture_142.dds` (image 308, 1054 by 78), shape #309, under `bwaui_panel_scoreboard`
- `bwaui_panel_scoreboard`: `bwa_uitexture_144.dds` (image 320, 139 by 63), shape #321, #323, under `bwaui_panel_scoreboard`
- `bwaui_panel_scoreboard`: `bwa_uitexture_145.dds` (image 325, 101 by 58), shape #326, under `bwaui_panel_scoreboard`
- `bwaui_layout_charactersheet`: `bwa_uitexture_104.dds` (image 16, 339 by 108), shape #17, under `CharacterSheetHeader`
- `bwaui_layout_charactersheet`: `bwa_uitexture_105.dds` (image 19, 339 by 141), shape #20, under `CharacterSheetHeader`
- `bwaui_overlay_gemini`: `bwa_uitexture_92.dds` (image 6, 128 by 128), shape #7, under `root`
- `bwaui_overlay_gemini`: `bwa_uitexture_114.dds` (image 8, 128 by 128), shape #9, under `root` This file is missing from the game, so it cannot be repaired.
- `bwaui_panel_disciplines`: `bwa_uitexture_106.dds` (image 71, 54 by 54), shape #72, under `btn_mtxLegacyUpsell`
- `bwaui_tutorial_viewer_window`: `bwa_uitexture_149.dds` (image 7, 143 by 792), shape #8, under `root`
- `bwaui_slot_new`: `bwa_uitexture_106.dds` (image 73, 54 by 54), shape #74, under `ConversionEffectIconButton`, `ConversionIconButton`, `ConversionIconButtonSelectedPress`, `IconSlot`, `IconSlotGoldFrame`
- `bwaui_character_select_statusdescription`: `bwa_uitexture_92.dds` (image 6, 33 by 28), shape #7, under `root`
- `bwaui_character_create_customize`: `bwa_uitexture_82.dds` (image 47, 64 by 64), shape #48, under `sliderThumb`
- `bwaui_library_components_src`: `bwa_uitexture_110.dds` (image 90, 39 by 39), shape #91, #371, under `icon`, `icon_shared_dontcompile`, `smallButtonIcon_shared-dont-compile5` This file is missing from the game, so it cannot be repaired.
- `bwaui_library_components_src`: `bwa_uitexture_111.dds` (image 92, 19 by 19), shape #93, #372, under `icon`, `icon_shared_dontcompile`, `smallButtonIcon_shared-dont-compile5` This file is missing from the game, so it cannot be repaired.
- `bwaui_library_components_src`: `bwa_uitexture_112.dds` (image 94, 19 by 19), shape #95, #373, under `icon`, `icon_shared_dontcompile`, `smallButtonIcon_shared-dont-compile5` This file is missing from the game, so it cannot be repaired.

## Appendix B Blend modes other than add

This is the complete list for RD-04, RD-05, RD-06 and RD-07. Each entry gives a parent symbol and the item inside it. `layer` needs no work.
The entries read `parent symbol > instance name or symbol`. `#n` is a character id without an export name. Repeated placements of the same pair are listed once.

### multiply (82 placements, 46 movies)

- `bwaui_achievement_tracker`: `#16 > #15`
- `bwaui_advancedclass_selection_window`: `#11 > #10`
- `bwaui_bank`: `#15 > #14`
- `bwaui_buttons`: `#13 > #12`, `#139 > #12`, `#458 > #12`
- `bwaui_chat`: `close > #27`, `drag > #27`, `emote > #27`, `arrow > #27`, `bottom > #27`
- `bwaui_collections`: `#189 > #188`, `#250 > #188`
- `bwaui_collections_inspect_window`: `#44 > #43`
- `bwaui_crew_crafting_inventory`: `#150 > #149`
- `bwaui_facial_reconstruction`: `#66 > #65`
- `bwaui_flair`: `#119 > #112`, `#131 > #112`, `#143 > #112`, `#156 > #112`
- `bwaui_freeflight_ship_hangar`: `ComponentUpgradeDivider > #39`, `ComponentUpgradeDivider > #42`
- `bwaui_galaxymap_shared`: `#23 > #9`
- `bwaui_gmpoi_test`: `#20 > #15`
- `bwaui_gmpoi_test2`: `#20 > #15`
- `bwaui_group_finder_popup`: `utilRenderer > mc_backAttach`
- `bwaui_guildlanding_tab`: `#143 > #142`
- `bwaui_guildlog`: `#59 > #58`
- `bwaui_guildlog_window`: `#60 > #59`
- `bwaui_guildroster_tab`: `#96 > #95`
- `bwaui_layout1`: `#25 > #24`
- `bwaui_layout2`: `#27 > #26`
- `bwaui_layout3`: `#24 > #23`
- `bwaui_layout4`: `#26 > #25`
- `bwaui_layout_loadouts`: `utilRenderer > mc_backAttach`
- `bwaui_layout_log_conquest_guild`: `ConquestPlanetDataGridItemRenderer > #30`
- `bwaui_layout_log_story`: `era_sm > #67`
- `bwaui_lib_lists`: `scrollbarMedThumb > #74`
- `bwaui_login_rewards`: `#162 > #159`, `weeklyBigItemRenderer > #159`, `rewardItemRenderer > #159`, `subReward > #159`, `subRewardBig > #159`, `pvpItemRenderer > #159`
- `bwaui_macrobinoculars_window`: `#51 > mc_background`
- `bwaui_mailview`: `#11 > #10`
- `bwaui_minimap`: `btnFilter > #27`
- `bwaui_mission_reward`: `#26 > #25`
- `bwaui_mtx_buttons`: `#10 > #9`
- `bwaui_mtxstore_items`: `#146 > #145`
- `bwaui_mtxstore_window`: `#45 > #44`, `#82 > #81`
- `bwaui_overlay_carbonite_melt`: `#60 > #59`
- `bwaui_panel_abilitytree`: `btn_image_noSelect > mc_backAttach`, `btn_image_select > mc_backAttach`
- `bwaui_panel_comlink_plc`: `keybutton > #3`
- `bwaui_panel_outfitter`: `weaponOutfitOverlay > #51`
- `bwaui_panel_scoreboard`: `rewardItemRenderer > #99`
- `bwaui_questtracker`: `trackedEventMetaCoreIR > #80`, `#211 > #210`
- `bwaui_ship`: `buttonOutfitTabRight > #13`, `buttonOutfitTabRight > #22`, `buttonOutfitTab > #22`, `buttonOutfit > #34`, `buttonOutfit > #40`
- `bwaui_social_center`: `#16 > #15`
- `bwaui_stronghold_management`: `#10 > #9`
- `bwaui_warzonequeue`: `#19 > #18`
- `bwaui_worldmap`: `trackedEventMetaCoreIR > #118`

### subtract (28 placements, 10 movies)

- `bwaui_flair`: `#656 > #177`, `#1093 > #177`, `#1125 > #177`
- `bwaui_guildlanding_tab`: `#226 > #105`, `#226 > mc_perkShip`, `#231 > #105`, `#231 > mc_perkShip`, `#236 > #105`
- `bwaui_item_modification`: `upgradePanelExpandButton > #183`
- `bwaui_lib_buttons`: `btn_panelExpand > collapse`
- `bwaui_library_components`: `btnPanelExpand > collapse`
- `bwaui_library_components_src`: `btnPanelExpand > collapse`
- `bwaui_pulldown_window`: `#31 > #24`
- `bwaui_pulldown_window_with_title`: `#137 > #132`
- `bwaui_questtracker`: `#97 > #93`, `#101 > #97`, `#185 > #181`
- `bwaui_worldmap`: `#157 > #140`, `quickTravelItemRenderer > #199`, `eventsItemRenderer > #199`, `#316 > #313`, `#320 > #316`

### darken (9 placements, 3 movies)

- `bwaui_galaxymap_shared`: `eventItemRenderer > #109`, `eventNestedRenderer > #109`
- `bwaui_layout5`: `#10 > #3`
- `bwaui_mtxstore_items`: `#10 > #3`, `#51 > #3`, `#53 > #3`, `#55 > #3`, `#93 > #3`, `#95 > #3`

### lighten (5 placements, 1 movies)

- `bwaui_galaxymap_shared`: `#182 > #163`, `#182 > #167`, `#182 > #171`, `#182 > #175`, `#182 > #179`

### screen (11 placements, 8 movies)

- `bwaui_character_create_customize`: `sliderThumb > #50`
- `bwaui_lib_buttons`: `btn_bar_tab > #107`
- `bwaui_library_components`: `btnTab > #339`, `btn_bar_tab > #339`
- `bwaui_library_components_src`: `btn_chara_slider_thumb > #49`, `btn_bar_tab > #632`
- `bwaui_panel_comlink_npc`: `isTypingAnim > #47`
- `bwaui_panel_comlink_plc`: `keybutton > #9`, `isTypingAnim > #85`
- `bwaui_panel_scoreboard`: `btn_bar_tab > #87`
- `bwaui_quickslots`: `quickslotsBar > mc_tempAbilityBarAnimBase`

### overlay (24 placements, 6 movies)

- `bwaui_alignment_display`: `#7 > #5`, `#13 > #11`
- `bwaui_layout_log_story`: `viewLocked > smallButtonIcon`, `viewLocked > #34`, `era_sm > icoState`, `#87 > #61`
- `bwaui_panel_comlink_npc`: `DarkLightAnim > #57`
- `bwaui_panel_comlink_plc`: `DarkLightAnim > #95`
- `bwaui_questtracker`: `#96 > #95`
- `bwaui_worldmap`: `#139 > #138`

### hardlight (16 placements, 5 movies)

- `bwaui_achievement_popup_window`: `#11 > #10`
- `bwaui_flair`: `nameplate_flair > #616`, `nameplate_flair > #1208`
- `bwaui_overlay_snowstorm`: `#50 > #3`, `#50 > #34`
- `bwaui_panel_comlink_npc`: `DarkLightAnim > #57`
- `bwaui_panel_comlink_plc`: `keybutton > #3`, `DarkLightAnim > #95`, `#219 > #3`

### difference (2 placements, 1 movies)

- `bwaui_flair`: `#616 > #613`, `#623 > #622`

### invert (8 placements, 3 movies)

- `bwaui_flair`: `#616 > #613`, `#623 > #622`
- `bwaui_pulldown_window`: `#31 > #24`
- `bwaui_pulldown_window_with_title`: `#137 > #132`

### layer (45 placements, 5 movies)

- `bwaui_freeflight_power_settings`: `#11 > #5`, `#11 > #7`, `#11 > #9`, `#17 > #12`, `#17 > #13`, `#17 > #15`, `#23 > #18`, `#23 > #19`, `#23 > #21`, `#49 > #44`, `#49 > #47`, `#65 > #60`, `#65 > #63`, `#78 > #73`, `#78 > #76`
- `bwaui_library_components`: `InfluenceIndicator > #64`
- `bwaui_panel_lgc_basilisk`: `bwaui_panel_lgc_basilisk > #264`
- `bwaui_space_overlay`: `#119 > #116`, `#119 > #118`, `#121 > #110`, `#121 > #112`, `#121 > #114`, `#121 > #119`, `#122 > #121`, `#151 > #147`, `#151 > #149`, `as3.Space.ThrottleBar > #145`, `as3.Space.ThrottleBar > #153`, `#162 > #161`, `bwaui_space_overlay_fla.engineFillSettings_19 > #162`, `bwaui_space_overlay_fla.engineFillSettings_19 > #163`, `bwaui_space_overlay_fla.EngineBarMC_23 > #166`, `#178 > #173`, `#178 > #176`, `bwaui_space_overlay_fla.blasterFillSettingMC_8 > #185`, `bwaui_space_overlay_fla.blasterFillSettings_7 > bwaui_space_overlay_fla.blasterFillSettingMC_8`, `bwaui_space_overlay_fla.blasterFillSettings_7 > #187`, `bwaui_space_overlay_fla.blasterBarMC_11 > #190`, `#202 > #197`, `#202 > #200`
- `bwaui_space_overlay_foreground`: `as3.Space.MouseCursor > #5`, `as3.Space.MouseCursor > #7`, `as3.Space.MouseCursor > #9`

## Appendix C Host queries with wrong or missing answers

These lists come from a search of what each movie does with an answer. Only the type was judged. `getsIsGalacticSeasonActive` belongs to HB-15. `getsCharacterRenameState` and `getsIsContactFQNActiveCompanion` also belong to HB-15, because they answer a yes-or-no question with blank text, which counts as no. Three more queries belong to HB-18. `getsContactStatusOverride` answers a number in place of an object, and `getsDeepLinksForAssetWithTag` and `getsLoginRewardsMetaData` answer blank text in place of a list.

### Text queries with a wrong placeholder (HB-14)

- **Ours:** the fallback table returns `false` or 0 for queries that the movie converts with `ToString`. The movie then holds the word "false" or "0".
- **Boolean false converted to text (20):** `getsCanPurchaseGuildPerkReason`, `getsCharacterSheetTooltip`, `getsCharacterTooltipDescription`, `getsCharacterTooltipTitle`, `getsClassName`, `getsCollectionAssociatedItemBindingsTooltipByCollection`, `getsEnhancementTypeSlotName`, `getsFreeFlightComponentDescription`, `getsFreeFlightShipDescription`, `getsFreeFlightShipMasteryDescription`, `getsFreeFlightShipTooltip`, `getsInspectOriginClassName`, `getsPlayerGuildName`, `getsQuestName`, `getsRankedSoloTooltip`, `getsSCFFAccountStatusTooltip`, `getsSCFFComponentTooltip`, `getsSCFFShipTooltip`, `getsWorldMapPageName`, `getsXPEventTooltipString`.
- **Number converted to text (6):** `getsAbilityPackageTab`, `getsDeveloperOption`, `getsGuildMOTD`, `getsItemMatchingSlot`, `getsItemQuality`, `getsQuestJournalTree`. A "0" is correct for some of these. It is visibly wrong for `getsGuildMOTD`.
- **Movies:** the shared `as.GetsGeneral` class, mostly in `ui_hud`. Call sites of the wrappers include `getsPlayerGuildName`, `className`, `characterSheetTooltip` and `getCharacterTooltipTitle` (10 sites). No call of `questName` was found in `ui_hud`.

### Number queries with a list or blank text (HB-16)

- **Blank string converted to a number (7):** `getsAuctionSellersPrice`, `getsCurrentPvPType`, `getsDynamicEventType`, `getsGTNSearchType`, `getsInstanceFriends`, `getsItemAuctionSubcategory`, `getsListingFee`.
- **List answers that some movie converts to a number or to text (11):** `getsCreditEscrowAmount`, `getsGUIPlayerOptions`, `getsInspectCharacterName`, `getsInstanceGroupMembers`, `getsIsGalacticSeasonActive`, `getsItemReputationInfo`, `getsItemSlotPossiblePositions`, `getsPlayerItemRankStat`, `getsRecalibrateEnhancementCost`, `getsRecalibrateShellCost`, `getsStrongholdPurchaseConditionalRequirements`. `getsCreditEscrowAmount`, `getsRecalibrateEnhancementCost`, `getsRecalibrateShellCost` and `getsInstanceGroupMembers` are converted to numbers. `getsIsGalacticSeasonActive` is HB-15. The empty lists converted to text become a blank string, which does no harm.

### Queries with no answer (HB-17)

- **Names with no answer in the program (25):** `cmdGetAdvancedClassDetails`, `cmdGetAdvancedClassesForClass`, `cmdGetBackgroundDetails`, `cmdGetBackgroundsForClass`, `cmdGetBackgroundsInfo`, `cmdGetBodyInfo`, `cmdGetClassDetails`, `cmdGetFactionsInfo`, `cmdGetGendersInfo`, `cmdGetRandomName`, `cmdGetRecommendedBuild`, `cmdGetsNumberUnlockedCompanions`, `cmdGetsPlayerHasAnyCompanion`, `cmdLocalizedFormatDate`, `cmdLocalizedFormatTime`, `cmdLocalizedStringWithGenderVariant`, `getsBoostCount`, `getsBoostDeeplinkForSystem`, `getsCCSSliderSelections`, `getsCanUseVentureCharacterActions`, `getsGameDifficultyModes`, `getsOriginData`, `getsRelativeLevelColorToTarget`, `getsScaledQuestDifficultyForMember`, `getsStyleData`.
- **Movies:** the `cmdGet*` creator queries and the style, origin and difficulty queries belong to `bwaui_character_create`, which the program does not host (only the `flash_cc_shot` example answers some of them). In `ui_hud`, `localizedFormatDate` has 4 call sites, which include the grid view and the customer support summary. `getsBoostCount` has 1 call site.

### Queries that answer false in place of a list or object (HB-18)

- **Wrapper casts or indexes the answer (17):** `getsAbilityListByTab`, `getsAllAdvclassList`, `getsGTNBuyUpgrades`, `getsGTNFavoritesCount`, `getsGTNSellUpgrades`, `getsGUIFlashipConsoleData`, `getsLegacyMemberData`, `getsMirrorOption`, `getsPlayerVentureStageData`, `getsPvPRewardsMetaData`, `getsSeasonRewardsMetaData`, `getsSubscriberLoginRewards`, `getsTimedCompanionStatusOverrides`, `getsVentureAchievementData`, `getsVentureCategoryObjectives`, `getsVentureStageRewards`, `getsVentureTagProgress`.
- **Wrapper returns the answer as it is, so the wanted type depends on the caller (94, shape not verified):** `getsAchievementCategories`, `getsAchievementCategoryIds`, `getsAchievementTooltip`, `getsAchievementsByCategoryID`, `getsActiveGuildPerkSetBonus`, `getsAllCraftingStashItems`, `getsAllGuildLogEntries`, `getsAllGuildPerkRooms`, `getsAllGuildPerkSetBonuses`, `getsAllGuildPerksForPerkSlot`, `getsAllItemsInLegacyStash`, `getsAuctionCategories`, `getsAuctionDurationData`, `getsAuctionItemStats`, `getsBaseGuildLanderData`, `getsBaseLegacyInventoryOverflowData`, `getsCharacterTooltipFlair`, `getsClaimCount`, `getsCollectionCategoryItems`, `getsConqueredPlanets`, `getsConquestEventStatus`, `getsConquestPlanetScoreboard`, `getsConquestPlanets`, `getsCraftingProfession`, `getsDeeplinkForSystemWithFQN`, `getsDisciplineDescriptionData`, `getsDisciplineInfo`, `getsEnhancementSlotAmplifierData`, `getsEpisodeData`, `getsFreeFlightColorSwatches`, `getsFreeFlightComponentGrantedAbilities`, `getsFreeFlightComponentList`, `getsFreeFlightCrewAbilitiesData`, `getsFreeFlightCrewData`, `getsFreeFlightMajorComponentData`, `getsFreeFlightMinorComponentData`, `getsFreeFlightReadyShipList`, `getsFreeFlightShipData`, `getsFreeFlightUnlockedShipList`, `getsFreeFlightVehicleLongRangeMissileCounts`, `getsGalacticCommandDisintegrateAltRewardData`, `getsGroupFinderPotentialRoles`, `getsGuildBanData`, `getsGuildConquestStatus`, `getsGuildConquestTopMemberList`, `getsGuildCurrentLevelBonuses`, `getsGuildEditData`, `getsGuildLevelCurrentStatus`, `getsGuildStatusInfo`, `getsHasRespcPerk`, `getsIgnoreLegacyList`, `getsItemHasUnlockedInCollections`, `getsItemResearchAvailable`, `getsLegacyStashCapInfo`, `getsLegacyStashFilters`, `getsLegacyUnlockIconData`, `getsLgcPerkTooltipAwardReq`, `getsLgcPerkTooltipGeneral`, `getsLgcPerkTooltipPurchaseReq`, `getsLgcUnlockTooltipAwardReq`, `getsLgcUnlockTooltipGeneral`, `getsLgcUnlockTooltipPurchaseReq`, `getsLocalPlayerHeraldry`, `getsMTXSItemBaseDetails`, `getsMTXSItemExtendedDetails`, `getsMTXSMainDisplay`, `getsPerkIconData`, `getsQuestCanReset`, `getsRequisitionPoolDataByShipID`, `getsRequisitionPoolDataPerShip`, `getsSCFFBattleRecordShipStats`, `getsSCFFComponentUnlocked`, `getsSCFFComponentUpgradeData`, `getsSCFFScoreboardEarnings`, `getsSCFFScoreboardShipStats`, `getsSCFreeFlightVehicleHealth`, `getsSCFreeFlightVehicleShieldEnergy`, `getsShellAmplifierData`, `getsSoloActivities`, `getsSoloActivityInfo`, `getsSpaceCombatVehicleMissileStatus`, `getsSpaceCombatVehicleTorpedoStatus`, `getsStarfighterActiveLoadoutShipData`, `getsStoryEras`, `getsStrongholdMiscOptionsData`, `getsStrongholdOwnerLegacyNames`, `getsStrongholdUnlockedTitles`, `getsTrainerPrfBundles`, `getsTrainerSchematics`, `getsTrainerSubtypes`, `getsTutorialDetails`, `getsUnlockedFlairs`, `getsUnopenedMTXPacksInInventory`, `getsWorldDEPlanetary`.
- **Number or string answers that the wrapper returns as they are (38, shape not verified):** `cmdGetClassStoryCompletionData`, `getsAbilityIconData`, `getsAuctionUsableBy`, `getsAugmentTierName`, `getsChatChannels`, `getsCodexCategories`, `getsCodexCategoryCodices`, `getsCodexDetails`, `getsCompanionEquipped`, `getsCraftedItemSpec`, `getsEnhancementItemSlotName`, `getsFilteredCollectionItemsCount`, `getsGUIIconsTable`, `getsHighlightedActivityType`, `getsIDFromFQN`, `getsItemDestinedOwner`, `getsItemGift`, `getsMTXSItemCache`, `getsMatchmakingQueuedPlayers`, `getsMissionRewardParams`, `getsPersonalStatusAndRewards`, `getsPlayerEquipped`, `getsPvpTokensCount`, `getsQuestTimer`, `getsResetTimes`, `getsSchematicCost`, `getsSchematicSkillRequirement`, `getsSliderBlockTooltip`, `getsSubscriptionRestrictedFlashpointAccessValues`, `getsSubscriptionRestrictedOperationAccessValues`, `getsSubscriptionRestrictedRankedWarzoneAccessValues`, `getsSubscriptionRestrictedSpaceCombatAccessValues`, `getsSubscriptionRestrictedWarzoneAccessValues`, `getsUnopenedGCPacksInInventory`, `getsWorldDEMeta`, `getsWorldDEMetaByQuestId`, `getsWorldDEMetas`, `getsWorldDEPlanetaryByQuestId`.
- **Boolean false converted to a number (32, reads as 0, which does no harm):** `getsActivityValidity`, `getsAvaiableLoginRewardsCount`, `getsCharMaxLevel`, `getsCharacterTooltipToughness`, `getsConquestWorldEventBonus`, `getsCurrentPhaseType`, `getsDefaultBuyout`, `getsFreeFlightFleetRequisition`, `getsFreeFlightShipRequisition`, `getsFreeFlightVehicleLongRangeMissileState`, `getsFreeFlightVehicleMaxLoadedMissiles`, `getsGamePlatform`, `getsGroupPvPChallengeCreateState`, `getsGuildBankFunds`, `getsGuildBankGuildBux`, `getsGuildJoinTimeRestriction`, `getsGuildRankForPlayer`, `getsGuildStrongholdPrestigeMultiplier`, `getsInstanceGuildMembers`, `getsLegacyStrongholdPrestigeMultiplier`, `getsMTXSCartelCoinBalance`, `getsNextServerAlignmentResetTime`, `getsPlayerRestXP`, `getsPublicStrongholdRefreshTimeRemaining`, `getsPvPDeserterTimeRemaining`, `getsRemainingGuildBankCredits`, `getsSoloRankedEquippedItemRatingRequirement`, `getsSoloRankedValorRequirement`, `getsSubscriptionLevel`, `getsTweakableFloat`, `getsTweakableInteger`, `getsWarzoneTimerRemaining`.

## Appendix D Other complete lists

- **Classes that check Shift or Ctrl (IF-12):** `MissionRenderer`, `TrackedAchievement`, `MapIcon`, `IconButtonIdItem`, `ConversionIconButton`, `QuickTravelList`, `ScrollBar`, `BindPointIcon`, `BankBase`, `VendorWindow`, `MissionLogTreeListViewNode`, `MTXStashItemSelectionTreeListViewNode`, `SecureTrade`, both `itemClickSLObjectives` classes, `SlotPanel`, `CrewCraftingInventoryWindow`, `SWTORCurrencyTreeItemRenderer`, `GTNPurchasePanel`, `GTNPurchaseHeader`, `InventoryPanel`, `GuildBank`, `ShipSheet`, both achievement components, `MultiScrollingList`, `ShipModificationIcon`, `PlayerOutfitterPanel`, `MissionInventoryPanel` and `WeeklyItemRenderer`.
- **Rotated or nested `scale9Grid` clips (RD-12):** Rotated and scaled placements of grid symbols are in `bwaui_legacy_familytree` (`cntFrame`, -90 degrees), `bwaui_map_container` (#797, 45 and 135 degrees), `bwaui_slot` (#88), `bwaui_slot_new` (#78), `bwaui_treeview` (#130), `bwaui_guild_bank` (#12), `bwaui_character_preview_window` (#19), `bawui_galactic_command_pack_viewer` (#193), `bwaui_panel_disciplines`, `bwaui_panel_loadoutslist` and `bwaui_worldmap` (`btn_mtxLegacyUpsell`), `bwaui_panel_combatstylesicons` (#80), `bwaui_panel_comlink_plc` (#140, skewed), `bwaui_panel_inventory` (#18) and `bwaui_shard_panel` (#17).

## Appendix E Checklist by area

This is every behaviour that the workers compared. "Match (inferred)" means that no difference was found, but one side was not read in full. "Not used" means that no movie needs the feature.

### Movie loading and lifecycle

| Item | Status | Finding |
| --- | --- | --- |
| Object.watch | match |  |
| Array LOCALE | gap | SR-04 |
| String.localeCompare | not used |  |
| Number to string | gap | SR-05 |
| Math.min, Math.max | match |  |
| Math.round | match |  |
| LoadVars | not used |  |
| ASnative | not used |  |
| SharedObject | not used |  |
| System.capabilities.numControllers | gap | SR-01 |
| System.capabilities other values and has* | not used |  |
| gfxVersion, gfxPlayer, gfxLanguage | not used |  |
| TextSnapshot | not used |  |
| Sound and other classes Scaleform lacks | not used |  |
| parseInt | partial | SC-02 |
| ToNumber | match |  |
| Number to string | gap | SR-05 |
| Case sensitivity by SWF version | match |  |
| Slash paths and target resolution | match |  |
| `_root` in a loaded movie | match (inferred) |  |
| `_lockroot` | not used |  |
| Recursion limit and script limits | gap | SR-03 |
| Setting a member that names a child clip | match (inferred) |  |
| Action queue levels | gap | SR-09 |
| Frame scripts, order between parent and child clips | match (inferred) |  |
| DoInitAction timing | match |  |
| DoInitAction order across imports | match |  |
| registerClass and constructor order for timeline clips | match |  |
| Constructor inside `attachMovie` | match |  |
| initObject against constructor order | match |  |
| onClipEvent(initialize, construct) | match |  |
| onClipEvent(load) and script onLoad | gap | SR-09 |
| onUnload | unconfirmed |  |
| onLoadInit and onLoadComplete | gap | SR-08 |
| onLoadStart, onLoadProgress | match |  |
| onLoadError codes | not used |  |
| setInterval, setTimeout periods | match |  |
| Timers against frames | gap | SR-11 |
| Frame catch-up | gap | SR-06 |
| noInvisibleAdvance and hidden clips | gap | SR-02 |
| noAdvance | gap | SR-07 |
| continueAnimation | not used |  |
| Which load path is used | partial | SR-08 |
| MovieClipLoader load order | gap | SR-08 |
| unloadClip, unloadMovie | partial | GS-07 |
| loadMovie | not used |  |
| ImportAssets and shared libraries | match |  |
| Symbol lookup for attachMovie | gap | SR-10 |
| attachMovie at a used or too large depth | match |  |
| attachMovie at a negative depth | gap | SR-13 |
| swapDepths, getNextHighestDepth, getInstanceAtDepth | match |  |
| Timeline move or goto against script-placed clips | match |  |
| Text field or button replaced at a frame change | gap | SR-12 |
| removeMovieClip | match |  |
| Intervals after their clip is removed | match |  |
| References to removed movie clips (rebinding by path) | match |  |
| onEnterFrame and listeners after removal | match |  |
| Garbage collection | unconfirmed |  |

### Text and fonts

| Item | Status | Finding |
| --- | --- | --- |
| `text` get and set | partial | TF-07 |
| `htmlText` set | match |  |
| `htmlText` returned value | match (inferred) |  |
| `html` | match (inferred) |  |
| `textColor` | match (inferred) |  |
| `length` | match (inferred) |  |
| `type` | match (inferred) |  |
| `variable` | match (inferred) |  |
| `multiline` | match (inferred) |  |
| `wordWrap` flag | match (inferred) |  |
| `border`, `borderColor`, `background`, `backgroundColor` | match (inferred) |  |
| `embedFonts` | match (inferred) |  |
| `antiAliasType`, `gridFitType`, `thickness`, `sharpness` | partial | TF-08 |
| `CSMTextSettings` | partial | TF-08 |
| `password` | match (inferred) |  |
| `selectable`, `maxChars`, `restrict`, `tabIndex`, `hitTestDisable` | match, apart from the finding | IF-06 |
| `mouseWheelEnabled` | match (inferred) |  |
| `condenseWhite` | match (inferred) |  |
| `filters` set on a text field | not used |  |
| `filters` get | not used |  |
| `scroll`, `maxscroll`, `bottomScroll` | match (inferred) |  |
| `hscroll`, `maxhscroll` | partial | TF-20 |
| `onScroller`, `onChanged` | match (inferred) |  |
| `textWidth`, `textHeight` | partial | TF-15 |
| `autoSize` | partial | TF-13 |
| `verticalAlign` | partial | TF-13 |
| `verticalAutoSize` | partial | TF-06 |
| `textAutoSize` `shrink` and `fit` | partial | TF-05 |
| `textAutoSize` `center` and `right` | partial | TF-13 |
| `autoFit` | not used |  |
| `fontScaleFactor` | not used |  |
| `noTranslate` | not used |  |
| `isAbbreviated`, `abbreviate` | not used |  |
| `shadowAlpha`, `shadowAngle`, `shadowBlurX`, `shadowBlurY`, `shadowColor`, `shadowDistance`, `shadowQuality`, `shadowStrength` | partial | TF-14 |
| `shadowStyle`, `shadowOutline`, `shadowHideObject`, `shadowKnockOut` | not used |  |
| `blurX`, `blurY`, `blurStrength`, `outline`, `fauxBold`, `fauxItalic` | not used |  |
| `selectionBkgColor`, `selectionTextColor` | gap | TF-11 |
| `inactiveSelectionBkgColor`, `inactiveSelectionTextColor` | not used |  |
| `alwaysShowSelection` | match in effect |  |
| `noAutoSelection` | gap | IF-05 |
| `useRichTextClipboard`, `disableIME` | not used |  |
| `caretIndex` | gap | TF-02 |
| `selectionBeginIndex`, `selectionEndIndex` | not used |  |
| `numLines` | gap | TF-03 |
| `appendText`, `appendHtml` | gap | TF-04 |
| `setImageSubstitutions` | not used |  |
| `updateImageSubstitution` | not used |  |
| `getLineMetrics` | not used |  |
| `getCharBoundaries`, `getExactCharBoundaries`, `getCharIndexAtPoint`, `getLineIndexAtPoint`, `getLineIndexOfChar`, `getLineOffset`, `getLineText`, `getLineLength`, `getFirstCharInParagraph` | not used |  |
| `copyToClipboard`, `cutToClipboard`, `pasteFromClipboard` | not used |  |
| `getTextFormat`, `setTextFormat`, `getNewTextFormat`, `setNewTextFormat` | match (inferred) |  |
| `replaceSel`, `replaceText` | not used |  |
| `removeTextField`, `getDepth` | match (inferred) |  |
| IME style methods | not used |  |
| `TextFormat` `align`, `bold`, `color`, `font`, `indent`, `italic`, `leading`, `leftMargin`, `letterSpacing`, `size` | match (inferred) |  |
| `TextFormat` `blockIndent`, `bullet`, `rightMargin`, `tabStops`, `target`, `underline`, `url`, `kerning`, `alpha` | not used |  |
| `TextFormat.getTextExtent` | not used |  |
| `StyleSheet` | not used |  |
| `TextSnapshot` | not used |  |
| Tags `<b>`, `<i>`, `<u>` | match (inferred) |  |
| Tags `<br>`, `<BR>` | match (inferred) |  |
| Tag `<sbr>` | not used |  |
| Tag `<p>` and `align` | match (inferred) |  |
| Tag `<li>` | not used |  |
| Tags `<ul>` and `<s>` | match |  |
| Tag `<span>` and `class` | not used |  |
| Tag `<a>`, `asfunction:` and `event:` | not used |  |
| Tag `<tab>` | not used |  |
| Tag `<textformat>` with `blockindent`, `leading`, `leftmargin` | match (inferred) |  |
| `<textformat>` `indent`, `rightmargin`, `tabstops` | not used |  |
| Tag `<font>` with `face`, `color`, `size`, `kerning`, `letterSpacing` | match (inferred) |  |
| `<font alpha>` | not used |  |
| Tag `<img>` and its attributes | gap | TF-01 |
| Tag `<hl lid>` | gap | TF-10 |
| Entities | match (inferred). Scaleform accepts a numeric entity without a semicolon, and our copy does not |  |
| Malformed markup | partial | TF-21 |
| New line handling in HTML | match (inferred) |  |
| Line height (ascent plus descent) | match |  |
| Leading | match |  |
| Default leading when a format sets none | match (inferred) |  |
| 2 pixel gutter | match (inferred) |  |
| `autoSize` box width, including caret space | match |  |
| Word wrap and line break rules | match |  |
| Kerning | match (inferred) |  |
| Letter spacing | match (inferred) |  |
| Tab stops | not used |  |
| Alignment and justification | match (inferred) |  |
| Bullets | not used |  |
| Font lookup order | gap | TF-19 |
| Font name matching | match (inferred). Both sides match a family name and fall back between weights |  |
| Bold and italic fallback | gap | TF-09 |
| The nine font families in `swtor_fonts.gfx` | match (all faces with glyphs are registered) |  |
| Missing glyphs | partial | TF-18 |
| TrueType conversion in host `ttf.rs` | not applicable |  |
| Host `menu_text.rs` | not applicable |  |
| Glyph antialiasing and hinting | partial | TF-08 |
| Device text rules on fields without outlines | partial | TF-17 |
| Script references to replaced text fields | gap | TF-16 |
| Snapping to pixels | unconfirmed |  |
| Text colour alpha | match (inferred) |  |
| Text inside stretched clips | gap | TF-16 |
| Text under rotation | partial | TF-12 |
| Translator: static initial text | match (inferred) |  |
| Translator: `htmlText` | match |  |
| Translator: `text` set from script | partial | TF-07 |
| Translator: position of `loc:` | match |  |
| `_global.gfxExtensions` | match in effect (inferred) |  |

### Input and focus

| Item | Status | Finding |
| --- | --- | --- |
| `Selection.getFocus` | match |  |
| `Selection.setFocus`, including a controller index | match for the one controller |  |
| `Selection.setSelection` | match |  |
| `Selection.getCaretIndex`, `getBeginIndex`, `getEndIndex` | match |  |
| `Selection.onSetFocus` and its extra argument | partial | IF-15 |
| `MovieClip.onSetFocus` and its extra argument | partial | IF-15 |
| `Selection.findFocus` | gap | IF-02 |
| `Selection.captureFocus` | gap | IF-02 |
| `Selection.disableFocusAutoRelease` | match in effect |  |
| `Selection.alwaysEnableArrowKeys` | gap (no visible effect) | IF-02 |
| `Selection.disableFocusKeys` | gap | IF-04 |
| `Selection.disableFocusRolloverEvent` | gap | IF-03 |
| `Selection.numFocusGroups` | gap | IF-01 |
| `Selection.getFocusBitmask` | gap | IF-01 |
| `Selection.getControllerMaskByFocusGroup` | gap | IF-01 |
| `Selection.getControllerFocusGroup` | gap | IF-01 |
| `System.capabilities.numControllers` | gap | IF-01 |
| CLIK `UIComponent` focus path | partial | IF-01 |
| CLIK `FocusHandler` | partial | IF-01, IF-02 |
| CLIK `InputDelegate` | match |  |
| CLIK `TextInput` focus by click | match |  |
| CLIK `TextInput` focus by script | gap | IF-01 |
| `Mouse` listener arguments and buttons | partial | IF-09 |
| `Mouse` wheel listener | match for the delta and target |  |
| `onPress`, `onRelease`, `onReleaseOutside`, `onRollOver`, `onRollOut`, `onDragOver`, `onDragOut` | partial | IF-10 |
| Right and middle buttons | partial | IF-09, IF-11 |
| Aux handlers | partial | IF-11 |
| Double click | match for CLIK timing | IF-09 |
| `mouseIndex` in CLIK events | partial | IF-10 |
| `Mouse.getTopMostEntity` | partial | IF-08 |
| `hitTestDisable` in picking and `hitTest` | gap | IF-06 |
| The misspellings `topMostLevel` and `hitTestDisabled` | match |  |
| `topmostLevel` in picking | gap | IF-07 |
| `hitTest` basic use | match | IF-06 |
| `hitTest` fourth argument `ignoreInvisibleChildren` | not used |  |
| `hitArea` | not used |  |
| `useHandCursor` | match |  |
| `trackAsMenu` | not used |  |
| `enabled` | partial | GS-01, GS-03 |
| `_droptarget` | not used |  |
| `MovieClip.startDrag` and bounds | match |  |
| `Mouse.show` and `Mouse.hide` | match |  |
| `Mouse.setCursorType`, `getPosition`, `getButtonsState` | not used |  |
| Picking with masks | match |  |
| Picking invisible and zero alpha clips | match |  |
| Picking by shape, not bounds | match |  |
| Picking text fields | unconfirmed |  |
| Our new mouse pick rule | gap | GS-02 |
| The three "visible-only bounds" reward clips | not applicable |  |
| `Key` constants, `isDown`, `getCode`, `isToggled` | match in the player | IF-12 |
| `Key.getAscii` | not used |  |
| `Key` listener order | match |  |
| Key repeat | match |  |
| Tab navigation | gap | IF-02, IF-04 |
| Arrow navigation | gap | IF-02 |
| `_focusrect` | match |  |
| Character events | partial | IF-13 |
| Controller index arguments | partial | IF-15 |
| Gamepad codes 96 to 107 | match |  |
| Typing | match for single line fields |  |
| `restrict` | match |  |
| `maxChars` | match |  |
| Password fields | match |  |
| Multiline input | gap | IF-13 |
| Selection by mouse | match |  |
| Selection by key | gap | IF-14 |
| Caret drawing | match |  |
| Selection colors (`selectionBkgColor`, `selectionTextColor`, `alwaysShowSelection`) | gap | TF-11 |
| Clipboard | match |  |
| `noAutoSelection` | gap | IF-05 |
| Focus loss by click outside | unconfirmed |  |
| IME calls | not used |  |
| Drag cursor special case | gap | IF-06, IF-07 |
| Outfit drop special case | unconfirmed |  |
| Holocom special case | unconfirmed |  |
| Focus "moved" rule | unconfirmed |  |
| Host mouse events | partial | IF-09, IF-17 |
| Host key events | gap | IF-12 |
| `onGameClick` from the host | match |  |

### Drawing

| Item | Status | Finding |
| --- | --- | --- |
| Add formula and destination alpha | gap | RD-01 |
| Linear or sRGB blending over the scene | gap | RD-02 |
| topmostLevel | gap | RD-03 |
| Multiply over the scene | gap | RD-04 |
| Subtract | gap | RD-05 |
| Darken and Lighten | gap | RD-06 |
| Screen, Overlay, HardLight, Difference, Invert | gap | RD-07 |
| Blend nesting in groups | partial | RD-08 |
| Normal and Layer | match |  |
| Alpha and Erase | not used |  |
| Premultiplied alpha of the stage composite | match |  |
| Character creator Multiply path | not used |  |
| Blur, glow, drop shadow, colour matrix present | match |  |
| Filter kernel and quality | match |  |
| Glow and shadow composition | match |  |
| Blur width rounding | gap | RD-18 |
| Filter scaling with the object | unconfirmed |  |
| Inner and knockout filters | not used |  |
| Filters set by script | not used |  |
| Bevel and other filters | not used |  |
| Clip-depth masks and setMask | match |  |
| Nested masks and soft edges | match |  |
| Device text under masks | match |  |
| Rotated device text | gap | RD-11 |
| scrollRect | not used |  |
| scale9Grid, rotated and nested | partial | RD-12 |
| scale9Grid on bitmaps and script drawings | partial | RD-19 |
| Edge anti-aliasing (our copy smooths more, see Repairs in our code) | match |  |
| Curve tolerance, morph and script shapes | gap | RD-14 |
| Line scaling | partial | RD-13 |
| Hairlines, caps, joins | match |  |
| Gradients and the focal gradient | match |  |
| Bitmap fills | match |  |
| Scale of cached meshes (timeline shapes) | match |  |
| _xrotation, _matrix3d, default perspective and the scrolling text | gap | RD-10 |
| cacheAsBitmap | not used |  |
| _quality and edgeaaMode | not used |  |
| Visibility and alpha culling | match |  |
| Pixel snapping | unconfirmed |  |
| Colour transforms and alpha | match |  |
| Sub-images and atlas bleeding | match |  |
| Mipmaps and shrunk pictures | match |  |
| Whole pictures with no cut | gap | RD-15 |
| Resized pictures | gap | RD-17 |
| Missing pictures and compressed formats | match |  |
| BitmapData members and loadBitmap | match |  |
| attachBitmap | match |  |
| BitmapData.dispose and pixel methods | not used |  |
| img:// render targets | partial | RD-09 |
| Background colour and alpha | match |  |
| Scale mode and alignment | match |  |
| Stage.width and height (differs only with operating system scaling) | match |  |
| safeRect | not used |  |
| Frame rate and interpolation (Scaleform side inferred) | match |  |
| Nameplate distance and size | gap | RD-16 |
| Flytext drawing | unconfirmed |  |
| Live image compositing | unconfirmed |  |
| AS3 `scaleform.gfx` calls | gap | RD-20 |
| AS3 movies, quads and space overlays on screen | unconfirmed |  |
| Interface drawn after the 3D scene | match |  |

### Host bridge

| Item | Status | Finding |
| --- | --- | --- |
| Invoke, path resolution | match |  |
| Invoke, missing target | match |  |
| Invoke, argument conversion | partial | HB-03 |
| Invoke, return conversion | partial | HB-03 |
| Invoke, the `this` object | match (inferred) |  |
| Invoke before the movie is ready | partial |  |
| Invoke from inside a call | partial | HB-05 |
| Invoke listeners (`as.Invokes` dispatch) | match (inferred) |  |
| AS3 invoke | gap | HB-11 |
| SetVariable stickiness | gap | HB-04 |
| SetVariableArray | gap | HB-04 |
| `set_avm1_path`, watch handlers | match |  |
| `setVarAndCache` | partial |  |
| GetVariable | partial |  |
| Object handles | partial |  |
| Value: undefined, null | partial |  |
| Value: boolean, number | match |  |
| Value: integer | partial |  |
| Value: 64-bit identifier | gap | HB-03 |
| Value: enum | not used |  |
| Value: string, blank string | match (inferred) |  |
| Value: array | match (inferred) |  |
| Value: list result type | match (inferred) |  |
| Value: object | unconfirmed |  |
| Value: MovieClip | partial |  |
| ExternalInterface, synchronous result | match |  |
| ExternalInterface, unknown name | match (inferred) |  |
| ExternalInterface, exceptions | match (inferred) |  |
| ExternalInterface.available | match |  |
| ExternalInterface.addCallback | not used |  |
| ExternalInterface, nested order | partial | HB-05 |
| fscommand `setLanguage` | match |  |
| fscommand `setVarAndCache` | partial |  |
| fscommand, other names | partial | HB-12 |
| GetURL2 | match (inferred) |  |
| `enumerateProfiles` | match |  |
| `profileExist` | gap | HB-01 |
| `setGUIOption` | partial | HB-06 |
| `saveGUIProfile` | match |  |
| `loadGUIProfile` | partial | HB-06 |
| `deleteGUIProfile` | partial | HB-06 |
| `localizeStringWithTokens` | partial | GS-05, GS-06 |
| `getTimerExt` | match |  |
| `updateIconsRound` | gap | GS-04 |
| `verifyEmailFormat` | match (inferred) |  |
| `decodeHyperlink`, `Aux`, `Format` | partial | HB-07 |
| `setNameplatesScreenScale` | match |  |
| `onCustomFunctionsReady`, main movie | match |  |
| `onCustomFunctionsReady`, nameplates | gap | HB-02 |
| `onCustomFunctionsReady`, child movies | match (inferred) |  |
| `onCustomFunctionsReady`, secondary movies | gap | HB-02, HB-11 |
| `img://` grammar, names, size, case | match |  |
| `imgps://` | not used |  |
| Missing picture | partial | HB-08 |
| File extensions (`.swf` to `.gfx`) | match (inferred) |  |
| Reload of live render targets | match (inferred) |  |
| `loadBitmap` of `img://` | partial | HB-08 |
| `loadClip` of `img://` | not used |  |
| Release of pictures | match (inferred) |  |
| File opening, `/gfx/` roots | match (inferred) |  |
| File opening, language folders | match (inferred) |  |
| Missing files and load errors | match (inferred) |  |
| Translator, `loc:` format | partial | HB-09 |
| Translator, default table and fallback | match |  |
| Translator, language change | match (inferred) |  |
| Creation settings | partial |  |
| Advance(0) first | partial |  |
| Pause | unconfirmed |  |
| Visibility | match (inferred) |  |
| Several movies and their order | match (inferred) |  |
| Time passed to Advance | unconfirmed |  |
| Switching root movies | match (inferred) |  |
| Restart | match (inferred) |  |
| SetViewport, resolution | match (inferred) |  |
| UI scale | match (inferred) |  |
| Thread model and command timing | partial | HB-05, HB-10 |
| Clipboard | match |  |
| Log handler | match (inferred) |  |
| GUI profile XML format | match (inferred) |  |
| GUI profile functions | partial | HB-01, HB-06 |
| Hyperlinks | partial | HB-07, TF-10 |
| `panels.rs` | match (inferred) | HB-19 |
| `open_windows.rs` | match (inferred) |  |
| `manifest_swf.rs` | not used |  |
| `nameplates.rs` | partial | HB-02 |
| `invoke_table.rs`, `avm2_host.rs` | partial | HB-11 |
| `ext/` answers with a wrong type | gap | HB-14, HB-18 |
| `crates/openhero/src/flash/` | partial | HB-19 |
| Panel window repairs | unconfirmed | HB-13 |
| AS3 movies | gap | HB-11 |
| Text answers | gap | HB-14 |
| Yes-or-no answers | gap | HB-15 |
| Number answers | gap | HB-16 |
| Unanswered queries | gap | HB-17 |
| List and object answers | partial | HB-18 |
| `_root` function result types | partial | HB-01, HB-07 |
| Host repairs | partial | HB-19 |

### Script instructions and classes

| Item | Status | Finding |
| --- | --- | --- |
| End | match |  |
| Play | match |  |
| Stop | match |  |
| Subtract | match |  |
| Multiply | match |  |
| Divide | partial | SC-17 |
| Not | partial | SC-11 |
| Pop | match |  |
| ToInteger | match |  |
| GetVariable | match |  |
| SetVariable | match for names and paths that resolve |  |
| StringAdd | match |  |
| SetProperty | gap | SC-18 |
| Trace | match |  |
| CastOp | match |  |
| ImplementsOp | match |  |
| RandomNumber | match |  |
| GetTime | partial | SC-16 |
| Delete | match |  |
| DefineLocal | match |  |
| CallFunction | match |  |
| Return | match |  |
| Modulo | match |  |
| NewObject | match |  |
| InitArray | match |  |
| InitObject | match |  |
| TypeOf | match |  |
| TargetPath | match |  |
| Add2 | match |  |
| Less2 | match |  |
| Equals2 | partial | SC-13 |
| ToNumber | partial | SC-17 |
| ToString | match, apart from the finding | SR-05 |
| PushDuplicate | match |  |
| GetMember | partial | SC-12 |
| SetMember | gap in part | SC-12, SC-18 |
| Increment | gap | SC-03 |
| Decrement | match |  |
| CallMethod | match |  |
| NewMethod | match |  |
| InstanceOf | match (primitive `instanceof String` unconfirmed) |  |
| Enumerate2 | partial | SC-10 |
| BitAnd | match |  |
| BitOr | match |  |
| BitXor | match |  |
| BitLShift | match |  |
| BitRShift | match |  |
| StrictEquals | match |  |
| Greater | match |  |
| Extends | match |  |
| GotoFrame | match |  |
| StoreRegister | match |  |
| ConstantPool | match |  |
| GoToLabel | match |  |
| DefineFunction2 | match |  |
| Push | match |  |
| Jump | match |  |
| GetURL2 | match (all 8 sites are FSCommand calls) |  |
| DefineFunction | match |  |
| If | match |  |
| GotoFrame2 | partial | SC-14 |
| `Array` constructor and `Array()` | match |  |
| `Array.length` writes | match |  |
| `Array` holes in `join` and `for..in` | match |  |
| `Array.push`, `pop`, `shift`, `unshift`, `reverse` | match, apart from the finding | SC-09 |
| `Array.join`, `concat` | match |  |
| `Array.splice`, `slice` | partial | SC-09 |
| `Array.toString` | match |  |
| `Array.valueOf` | partial (no use found) |  |
| `Array.sort` | gap in part | SC-01, SC-04, SC-05 |
| `Array.sortOn` | gap in part | SC-01, SC-04, SC-06 |
| `Array.LOCALE` | gap | SR-04 |
| `String.charAt`, `charCodeAt`, `substring`, `slice`, `split`, `fromCharCode` | partial | SC-08 |
| `String.substr` | partial | SC-07 |
| `String.indexOf`, including the empty pattern and negative start | match |  |
| `String.lastIndexOf` | match in normal use. It differs for no argument, an empty pattern with a start, and an undefined start. No use found |  |
| `String.split` with a trailing delimiter | match |  |
| `String.toUpperCase`, `toLowerCase` on accented letters | partial | SC-24 |
| `String.concat`, `toString`, `length` | match |  |
| `Number.toString` with a radix | match for whole non-negative numbers. Fractions and NaN with a radix are unconfirmed |  |
| `Number.NaN` | match |  |
| `Number.MIN_VALUE` | partial | SC-23 |
| `Math.round`, `ceil`, `abs`, `random` | match |  |
| `Math.min`, `max` | match |  |
| `Math.floor`, `sqrt`, `sin`, `cos`, `acos`, `atan`, `atan2`, `log`, `pow` | match (Scaleform calls the C library) |  |
| `Math.PI`, `LOG10E` | match (standard constants, not dumped) |  |
| `new Date()` local time | match (both use the current offset from UTC) |  |
| `Date.toString` format | unconfirmed (our copy was not rechecked, no movie use found) |  |
| `Date` getters `getTime`, `getDate`, `getDay`, `getMonth`, `getFullYear`, `getYear`, `getHours`, `getMinutes`, `getSeconds`, and `setTime` | match |  |
| Invalid dates | not used |  |
| `Object.registerClass` | match (argument checks only) |  |
| `Object.addProperty` | match for the 9541 three-argument uses. A missing setter differs and is not used |  |
| `Object.watch` | match |  |
| `Object.hasOwnProperty`, `toString` | match on plain objects |  |
| `Object.unwatch`, `isPropertyEnumerable`, `isPrototypeOf` | not used |  |
| `ASSetPropFlags` | match |  |
| `Function.apply` | match. Scaleform passes no `this` for a null first argument and our copy passes `_global`. No use found where this shows |  |
| `Function.call` | match (same null `this` rule as `apply`) |  |
| `arguments`, `arguments.callee`, `arguments.caller` | match |  |
| `Boolean()` | match, apart from the finding | SC-11 |
| `Error` class | not used |  |
| `parseInt` | gap | SC-02 |
| `parseFloat` | match (Scaleform also accepts "inf", "nan" and hex) |  |
| `isNaN` | match |  |
| `isFinite` | match |  |
| `escape`, `unescape` | not used |  |
| `setInterval`, `clearInterval` | gap | SR-11 |
| `getTimer` | partial | SC-16 |
| `AsBroadcaster.initialize`, `broadcastMessage`, `removeListener` | match in outline |  |
| `addListener` | partial | SC-15 |
| `XML` parsing: `new XML`, `parseXML`, `ignoreWhite` | partial | SC-20, SC-21 |
| `XMLNode` members `attributes`, `firstChild`, `nextSibling`, `childNodes`, `nodeName`, `nodeValue` | match |  |
| `appendChild`, `removeNode`, `createElement`, `createTextNode` | match in outline (Scaleform argument checks read only) |  |
| `XML.toString`, `XMLNode.toString` | partial | SC-19 |
| `XML.load` and `onLoad` | partial | SC-21 |
| `XML.cloneNode`, `insertBefore` | not used |  |
| `flash.geom.Point` constructor, `ColorTransform` constructor, `Matrix` constructor, `Rectangle` constructor | match for argument counts (the movies use only 0 or 2, 0 or 8, 0, and 4 arguments) |  |
| `Point.add`, `clone`, `distance`, `polar`, `interpolate` | match |  |
| `Point.normalize` | partial | SC-22 |
| `Matrix.createGradientBox`, `rotate`, `scale` | match (Scaleform computes in single precision) |  |
| `Rectangle.intersects` and the edge and corner getters | match |  |
| `ColorTransform` properties and `rgb` | match (Scaleform stores single precision) |  |
| `Transform` constructor, `matrix`, `colorTransform` | match for the unit scaling in the getters. The setters were read only in outline |  |
| `Color` constructor and `setRGB` (1 use each) | match |  |

## Appendix F Every feature the movies use

This list holds 671 names and features found in the movies, grouped by status. A name that several classes share has the status of the least certain one. "Unconfirmed" means that nobody compared both sides in full.

### Scaleform extension members

- **Gap (13):** `_matrix3d` (RD-10), `_xrotation` (RD-10), `appendHtml` (TF-04), `appendText` (TF-04), `caretIndex` (TF-02), `hitTestDisable` (IF-06), `noAdvance` (SR-07), `noAutoSelection` (IF-05), `noInvisibleAdvance` (SR-02), `numLines` (TF-03), `selectionBkgColor` (TF-11), `selectionTextColor` (TF-11), `topmostLevel` (IF-07, RD-03).
- **Partial (13):** `loadBitmap` (HB-08), `mouseIndex` (IF-10), `shadowAlpha` (TF-14), `shadowAngle` (TF-14), `shadowBlurX` (TF-14), `shadowBlurY` (TF-14), `shadowColor` (TF-14), `shadowDistance` (TF-14), `shadowQuality` (TF-14), `shadowStrength` (TF-14), `textAutoSize` (TF-05, TF-13), `verticalAlign` (TF-13), `verticalAutoSize` (TF-06).
- **Not used (2):** `getLineMetrics`, `setImageSubstitutions`.
- **Match (2):** `alwaysShowSelection`, `gfxExtensions`.

### Classes and global objects

- **Gap (4):** `Array` (SR-04), `Number` (HB-16, SR-05), `Selection` (IF-01 to IF-04), `System` (IF-01, SR-01).
- **Partial (4):** `Mouse` (IF-09), `MovieClip` (IF-15, SR-13), `Object` (SC-06), `String` (SC-07, SC-08, SC-24).
- **Match (7):** `AsBroadcaster`, `Function`, `Key`, `Math`, `Stage`, `TextField`, `flash`.

### Constructors

- **Gap (2):** `Array` (SR-04), `MovieClipLoader` (SR-08).
- **Partial (3):** `Object` (SC-06), `String` (SC-07, SC-08, SC-24), `XML` (SC-19 to SC-21).
- **Unconfirmed (1):** `Date`.
- **Match (8):** `Color`, `TextFormat`, `flash.filters.GlowFilter`, `flash.geom.ColorTransform`, `flash.geom.Matrix`, `flash.geom.Point`, `flash.geom.Rectangle`, `flash.geom.Transform`.

### Functions on _root

- **Gap (3):** `localizeStringWithTokens` (GS-05, GS-06), `profileExist` (HB-01), `updateIconsRound` (GS-04).
- **Partial (3):** `deleteGUIProfile` (HB-06), `loadGUIProfile` (HB-06), `setGUIOption` (HB-06).
- **Match (5):** `enumerateProfiles`, `getTimerExt`, `saveGUIProfile`, `setNameplatesScreenScale`, `verifyEmailFormat`.

### Global functions

- **Gap (3):** `Array` (SR-04), `clearInterval` (SR-11), `setInterval` (SR-11).
- **Match (3):** `ASSetPropFlags`, `Boolean`, `isNaN`.

### Members

- **Gap (22):** `_height` (GS-08), `_visible` (SC-18), `_width` (GS-08), `attachMovie` (SR-10), `blendMode` (GS-01, RD-01), `getBounds` (GS-08, GS-10), `gotoAndPlay` (GS-09), `gotoAndStop` (GS-09), `hitTest` (IF-06), `italic` (TF-09), `loadClip` (SR-08), `onDragOut` (GS-02, IF-10), `onDragOver` (GS-02, IF-10), `onKeyDown` (IF-04, IF-15), `onLoad` (SC-21, SR-09), `onLoadComplete` (SR-08), `onLoadInit` (SR-08), `onRollOut` (GS-02, IF-03, IF-10), `onRollOver` (GS-02, IF-03, IF-10), `sort` (SC-01), `sortOn` (SC-01), `strength` (TF-14).
- **Partial (35):** `MIN_VALUE` (SC-23), `_listeners` (SC-15), `addListener` (IF-09, SC-15), `autoSize` (TF-13), `charAt` (SC-08), `charCodeAt` (SC-08), `createTextField` (GS-11), `enabled` (GS-01, GS-03), `globalToLocal` (GS-12), `hscroll` (TF-20), `ignoreWhite` (SC-20), `localToGlobal` (GS-12), `maxhscroll` (TF-20), `normalize` (SC-22), `onMouseDown` (IF-09), `onMouseMove` (IF-09), `onMouseUp` (IF-09), `onMouseWheel` (IF-09), `onPress` (IF-10), `onRelease` (IF-10), `onReleaseOutside` (IF-10), `onSetFocus` (IF-15), `parseXML` (SC-20), `scale9Grid` (RD-12, RD-19), `splice` (SC-09), `split` (SC-08), `substr` (SC-07), `substring` (SC-08), `tabIndex` (GS-12, IF-12), `textHeight` (TF-15), `textWidth` (TF-15), `toLowerCase` (SC-24), `toUpperCase` (SC-24), `unloadClip` (GS-07), `unloadMovie` (GS-07).
- **Unconfirmed (63):** `__proto__`, `add`, `align`, `alphaMultiplier`, `apply`, `attributes`, `b`, `beginBitmapFill`, `beginFill`, `blueMultiplier`, `bottom`, `call`, `clear`, `clone`, `color`, `concat`, `contentType`, `data`, `distance`, `endFill`, `focusEnabled`, `getDepth`, `greenMultiplier`, `height`, `hide`, `indexOf`, `initialize`, `left`, `length`, `lineGradientStyle`, `lineStyle`, `lineTo`, `load`, `loaded`, `log`, `matrix`, `maxChars`, `moveTo`, `onEnterFrame`, `onUnload`, `position`, `prototype`, `quality`, `redMultiplier`, `right`, `scale`, `selectable`, `show`, `size`, `slice`, `start`, `status`, `tabChildren`, `tabEnabled`, `target`, `text`, `toString`, `top`, `transform`, `type`, `width`, `x`, `y`.
- **Not used (4):** `addCallback`, `alpha`, `getPosition`, `onLoadError`.
- **Match (115):** `DOWN`, `END`, `ENTER`, `ESCAPE`, `HOME`, `LEFT`, `NaN`, `RIGHT`, `SPACE`, `TAB`, `UP`, `_alpha`, `_currentframe`, `_focusrect`, `_name`, `_parent`, `_rotation`, `_target`, `_totalframes`, `_x`, `_xmouse`, `_xscale`, `_y`, `_ymouse`, `_yscale`, `addProperty`, `appendChild`, `attachBitmap`, `background`, `bold`, `border`, `bottomScroll`, `broadcastMessage`, `childNodes`, `colorTransform`, `condenseWhite`, `createElement`, `createEmptyMovieClip`, `createGradientBox`, `createTextNode`, `draw`, `filters`, `firstChild`, `font`, `getBytesLoaded`, `getBytesTotal`, `getDate`, `getDay`, `getFocus`, `getFullYear`, `getHours`, `getMinutes`, `getMonth`, `getNewTextFormat`, `getNextHighestDepth`, `getProgress`, `getSeconds`, `getStyle`, `getTextFormat`, `getTime`, `getYear`, `hasOwnProperty`, `html`, `htmlText`, `indent`, `interpolate`, `intersects`, `join`, `lastIndexOf`, `leading`, `leftMargin`, `letterSpacing`, `max`, `maxscroll`, `mouseWheelEnabled`, `multiline`, `nextSibling`, `nodeName`, `nodeValue`, `onChanged`, `onClose`, `onKeyUp`, `onKillFocus`, `onLoadStart`, `onResize`, `onScroller`, `onSelect`, `onSelectionChanged`, `password`, `play`, `pop`, `push`, `registerClass`, `removeListener`, `removeMovieClip`, `removeNode`, `restrict`, `rgb`, `rotate`, `scroll`, `setFocus`, `setMask`, `setNewTextFormat`, `setRGB`, `setSelection`, `setTextFormat`, `setTime`, `shift`, `startDrag`, `stop`, `swapDepths`, `unshift`, `useHandCursor`, `watch`, `wordWrap`.

### Static members

- **Gap (15):** `Array.CASEINSENSITIVE` (SR-04), `Array.DESCENDING` (SC-01), `Array.LOCALE` (SR-04), `Array.NUMERIC` (SC-01, SC-04), `Selection.captureFocus` (IF-02), `Selection.disableFocusKeys` (IF-04), `Selection.disableFocusRolloverEvent` (IF-03), `Selection.findFocus` (IF-02), `Selection.getControllerFocusGroup` (IF-01), `Selection.getControllerMaskByFocusGroup` (IF-01), `Selection.getFocusBitmask` (IF-01), `Selection.numFocusGroups` (IF-01), `System.capabilities` (IF-01), `System.capabilities.numControllers` (IF-01, SR-01), `flash.external` (HB-05).
- **Partial (9):** `Key.addListener` (IF-09, SC-15), `Mouse.addListener` (IF-09, SC-15), `Mouse.getTopMostEntity` (IF-08), `Selection.addListener` (IF-09, SC-15), `Stage.addListener` (IF-09, SC-15), `String.fromCharCode` (SC-08), `flash.display.BitmapData.loadBitmap` (HB-08), `flash.external.ExternalInterface` (HB-05), `flash.geom.Point` (SC-22).
- **Unconfirmed (11):** `Array.().length`, `Stage.align`, `Stage.height`, `Stage.width`, `flash.display.BitmapData.loadBitmap.().height`, `flash.display.BitmapData.loadBitmap.().width`, `flash.external.ExternalInterface.call`, `flash.external.ExternalInterface.call.apply`, `flash.geom.Point.distance`, `flash.geom.Point.polar.().x`, `flash.geom.Point.polar.().y`.
- **Match (58):** `AsBroadcaster.initialize`, `Key.ALT`, `Key.BACKSPACE`, `Key.CONTROL`, `Key.DOWN`, `Key.END`, `Key.ENTER`, `Key.ESCAPE`, `Key.HOME`, `Key.LEFT`, `Key.PGDN`, `Key.PGUP`, `Key.RIGHT`, `Key.SHIFT`, `Key.SPACE`, `Key.TAB`, `Key.UP`, `Key.getCode`, `Key.isDown`, `Key.removeListener`, `Math.LOG10E`, `Math.PI`, `Math.abs`, `Math.abs.().toString`, `Math.acos`, `Math.atan`, `Math.atan2`, `Math.ceil`, `Math.cos`, `Math.floor`, `Math.log`, `Math.max`, `Math.min`, `Math.pow`, `Math.random`, `Math.round`, `Math.round.().toString`, `Math.sin`, `Math.sqrt`, `Mouse.removeListener`, `Number.NaN`, `Object.registerClass`, `Selection.alwaysEnableArrowKeys`, `Selection.disableFocusAutoRelease`, `Selection.getBeginIndex`, `Selection.getCaretIndex`, `Selection.getEndIndex`, `Selection.getFocus`, `Selection.removeListener`, `Selection.setFocus`, `Selection.setSelection`, `Stage.removeListener`, `Stage.scaleMode`, `flash.display`, `flash.display.BitmapData`, `flash.filters`, `flash.geom`, `flash.geom.Point.polar`.

### Extension members on built-in classes

- **Gap (9):** `LOCALE` (SR-04), `captureFocus` (IF-02), `disableFocusKeys` (IF-04), `disableFocusRolloverEvent` (IF-03), `findFocus` (IF-02), `getControllerFocusGroup` (IF-01), `getControllerMaskByFocusGroup` (IF-01), `getFocusBitmask` (IF-01), `numFocusGroups` (IF-01).
- **Partial (1):** `getTopMostEntity` (IF-08).
- **Match (4):** `alwaysEnableArrowKeys`, `disableFocusAutoRelease`, `hitTestDisabled`, `topMostLevel`.

### Script instructions

- **Gap (2):** `SetProperty` (SC-18), `Increment` (SC-03).
- **Partial (9):** `Divide` (SC-17), `Not` (SC-11), `GetTime` (SC-16), `Equals2` (SC-13), `ToNumber` (SC-17), `GetMember` (SC-12), `SetMember` (SC-12), `Enumerate2` (SC-10), `GotoFrame2` (SC-14).
- **Match (50):** `End`, `Play`, `Stop`, `Subtract`, `Multiply`, `Pop`, `ToInteger`, `GetVariable`, `SetVariable`, `StringAdd`, `Trace`, `CastOp`, `ImplementsOp`, `RandomNumber`, `Delete`, `DefineLocal`, `CallFunction`, `Return`, `Modulo`, `NewObject`, `InitArray`, `InitObject`, `TypeOf`, `TargetPath`, `Add2`, `Less2`, `ToString`, `PushDuplicate`, `Decrement`, `CallMethod`, `NewMethod`, `InstanceOf`, `BitAnd`, `BitOr`, `BitXor`, `BitLShift`, `BitRShift`, `StrictEquals`, `Greater`, `Extends`, `GotoFrame`, `StoreRegister`, `ConstantPool`, `GoToLabel`, `DefineFunction2`, `Push`, `Jump`, `GetURL2`, `DefineFunction`, `If`.

### File tags

- **Gap (7):** `DoAction` (SR-09), `DefineMorphShape` (RD-14), `ExportAssets` (SR-10), `PlaceObject3` (RD-01, RD-04 to RD-07, RD-18), `SymbolClass` (HB-11), `DoABC` (HB-11), `DefineSceneAndFrameLabelData` (HB-11).
- **Partial (4):** `DefineEditText` (TF-05, TF-08, TF-17), `DefineFont3` (TF-08, TF-18, TF-19), `DefineScalingGrid` (RD-12, RD-19), `DefineShape4` (RD-13).
- **Unconfirmed (3):** `DefineText`, `DefineButton2`, `CSMTextSettings`.
- **Match (19):** `End`, `ShowFrame`, `DefineShape`, `SetBackgroundColor`, `DefineShape2`, `Protect`, `PlaceObject2`, `RemoveObject2`, `DefineShape3`, `DefineBitsLossless2`, `DefineSprite`, `FrameLabel`, `DoInitAction`, `FileAttributes`, `ImportAssets2`, `Metadata`, `ExporterInfo (GFx)`, `DefineSubImage (GFx)`, `DefineExternalImage2 (GFx)`.

### File features

- **Gap (19):** `place: has class name` (HB-11), `blend: PlaceObject3 add` (RD-01), `blend: PlaceObject3 darken` (RD-06), `blend: PlaceObject3 difference` (RD-07), `blend: PlaceObject3 hardlight` (RD-07), `blend: PlaceObject3 invert` (RD-07), `blend: PlaceObject3 lighten` (RD-06), `blend: PlaceObject3 multiply` (RD-04), `blend: PlaceObject3 overlay` (RD-07), `blend: PlaceObject3 screen` (RD-07), `blend: PlaceObject3 subtract` (RD-05), `fill: morph linear gradient` (RD-14), `fill: morph radial gradient` (RD-14), `fill: morph solid` (RD-14), `misc: AS3 tag 76` (HB-11), `misc: AS3 tag 82` (HB-11), `misc: DoAction inside a sprite` (SR-09), `misc: DoAction on root timeline` (SR-09), `misc: FileAttributes flags=0x18 (AS3=1 useGPU=0 useDirectBlit=0 hasMetadata=1 useNetwork=0)` (HB-11).
- **Partial (15):** `line: noHScale` (RD-13), `line: noVScale` (RD-13), `shape: DefineShape4 usesNonScalingStrokes` (RD-13), `shape: DefineShape4 usesScalingStrokes` (RD-13), `edit: HTML` (TF-01, TF-10, TF-21), `edit: UseOutlines` (TF-17), `editv: font Arial` (TF-08, TF-17), `editv: font Aurek-Besh` (TF-08, TF-17), `editv: font Franklin Gothic Medium Cond` (TF-08, TF-17), `editv: font SWEuro` (TF-08, TF-17), `editv: font SWTOREuro` (TF-08, TF-17), `editv: font Trajan Pro 3 Semibold` (TF-08, TF-17), `misc: DefineScalingGrid` (RD-12, RD-19), `misc: scale9 target exported` (RD-12, RD-19), `misc: scale9 target not exported` (RD-12, RD-19).
- **Unconfirmed (4):** `buttoncond: DefineButton2 total`, `misc: CSMTextSettings thickness=0 sharpness=0`, `misc: CSMTextSettings useFlashType=1 gridFit=1`, `misc: CSMTextSettings useFlashType=1 gridFit=2`.
- **Match (65):** `place: PlaceObject2 total`, `place: PlaceObject3 total`, `place: clip depth (mask layer)`, `place: has color transform`, `place: has instance name`, `place: has ratio`, `place: move`, `place: visible byte=0`, `place: visible byte=1`, `blend: PlaceObject3 layer`, `blend: PlaceObject3 normal`, `filter: PlaceObject3 Blur`, `filter: PlaceObject3 ColorMatrix`, `filter: PlaceObject3 DropShadow`, `filter: PlaceObject3 Glow`, `filterflags: Blur passes=1`, `filterflags: Blur passes=2`, `filterflags: Blur passes=3`, `filterflags: DropShadow inner=0 knockout=0 composite=1 passes=1`, `filterflags: DropShadow inner=0 knockout=0 composite=1 passes=3`, `filterflags: Glow inner=0 knockout=0 composite=1 passes=1`, `filterflags: Glow inner=0 knockout=0 composite=1 passes=2`, `filterflags: Glow inner=0 knockout=0 composite=1 passes=3`, `fill: bitmap fill with id 65535`, `fill: clipped bitmap`, `fill: clipped bitmap, not smoothed`, `fill: focal gradient`, `fill: linear gradient`, `fill: radial gradient`, `fill: repeating bitmap`, `fill: solid`, `gradient: spread reflect`, `gradient: stops=2`, `gradient: stops=3`, `gradient: stops=4`, `gradient: stops=5`, `gradient: stops=6`, `line: LineStyle`, `line: LineStyle2 total`, `line: endCap none`, `line: endCap square`, `line: has fill`, `line: join bevel`, `line: join miter`, `line: noClose`, `line: pixelHinting`, `line: startCap none`, `line: startCap square`, `edit: HasFont`, `edit: HasLayout`, `edit: HasText`, `edit: HasTextColor`, `edit: Multiline`, `edit: NoSelect`, `edit: ReadOnly`, `edit: WasStatic`, `edit: WordWrap`, `edit: total`, `editv: align center`, `editv: align left`, `editv: align right`, `editv: non-zero leading`, `clipev: construct`, `misc: FileAttributes flags=0x00 (AS3=0 useGPU=0 useDirectBlit=0 hasMetadata=0 useNetwork=0)`, `misc: FileAttributes flags=0x10 (AS3=0 useGPU=0 useDirectBlit=0 hasMetadata=1 useNetwork=0)`.

### Text markup

- **Gap (8):** `<hl> (tag)` (TF-10), `<hl> lid` (TF-10), `<img> (tag)` (TF-01), `<img> height` (TF-01), `<img> hspace` (TF-01), `<img> src` (TF-01), `<img> vspace` (TF-01), `<img> width` (TF-01).
- **Match (20):** `<b> (tag)`, `<font> (tag)`, `<font> color`, `<font> face`, `<font> kerning`, `<font> letterSpacing`, `<font> size`, `<p> (tag)`, `<p> align`, `<sbr> (tag)`, `<BR> (tag)`, `<br> (tag)`, `<font> letterspacing`, `<i> (tag)`, `<textformat> (tag)`, `<textformat> blockindent`, `<textformat> leading`, `<textformat> leftmargin`, `<u> (tag)`, `<ul> (tag)`.

### Loading calls

- **Gap (2):** `MovieClipLoader` (SR-08), `loadClip` (SR-08).
- **Partial (3):** `unloadClip` (GS-07), `loadBitmap` (HB-08), `unloadMovie` (GS-07).
- **Match (2):** `GetURL2`, `string literal`.

### Loading patterns

- **Gap (7):** `loadClip ConversionBaseUI.loadAssets (resourceURL .swf)` (SR-08), `loadClip SWTORPanelGroup.createOrShowPanel (panelSource .gfx)` (SR-08), `loadClip LoadingPanel.planetLoadscreen` (SR-08), `loadClip OverlayWindow (bwaui_overlay_ .gfx)` (SR-08), `loadClip LegacyWindow.loadVentures` (SR-08), `<img src=img://> in HTML` (TF-01), `AS3 movies (DoABC)` (HB-11).
- **Partial (8):** `ExternalInterface.call` (HB-03, HB-05), `ExternalInterface.call through apply` (HB-03, HB-05), `FSCommand (GetURL2)` (HB-12), `unloadMovie (MapContainer.unLoadAssets)` (GS-07), `unloadMovie (com.scaleform.Window.onClickBtnClose)` (GS-07), `loadBitmap img://gfx` (HB-08), `loadBitmap img://rtt_` (RD-09), `FontLib and font names` (TF-19).
- **Match (2):** `loadBitmap img://stageName`, `ImportAssets2 shared libraries`.
