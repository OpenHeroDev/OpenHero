# How SWTOR's interface movies work

SWTOR draws its interface with Scaleform, a version of Flash made for games. Each window is a movie file with art, text fields, animations and ActionScript 2 code. This document describes what a program has to do to draw and run these movies as the game does. It was written while the galaxy map was rebuilt in Bevy, so the map supplies most of the examples. The map itself is described in [`GALAXY-MAP-SPEC.md`](GALAXY-MAP-SPEC.md).

Three other documents cover neighbouring subjects:

- [`SCALEFORM-INTERFACE-SPEC.md`](SCALEFORM-INTERFACE-SPEC.md) lists the functions that the movies and the game call on each other.
- [`FLASH-MENU-INJECTION-REFERENCE.md`](FLASH-MENU-INJECTION-REFERENCE.md) explains how OpenHero adds its own menus to the game's movies.
- [`SCALEFORM-RUFFLE-GAP-AUDIT.md`](SCALEFORM-RUFFLE-GAP-AUDIT.md) lists where OpenHero's Flash player, Ruffle, differs from Scaleform.

Section 12 lists what is inferred and what is still unknown. Everything else was read from the movies or compared with pictures of the live game.

---

## 1. Movie files

The movies are in the folder `/resources/gfx/` of the game's archives. A movie file is a normal Flash file (SWF) with a different name in its first three bytes and some tags of Scaleform's own. `CFX` marks a compressed file and `GFX` an uncompressed one. The compression is zlib and starts after the first 8 bytes, as in a compressed SWF.

The installation that was examined has 448 interface movies. `ui_hud` holds the code of the whole HUD, and it has no art of its own for most windows. The art is in movies whose names begin with `bwaui_`. A window's code loads its art by the movie's name while the game runs.

### Scaleform's own tags

| Tag | Content |
| --- | --- |
| 1000 | Information about the program that exported the movie. It has no effect on the picture. |
| 1008 | A rectangle that is cut from a picture sheet, with the character number that the cut gets. |
| 1009 | An outside picture, by its file name and its size. |

### The two kinds of outside picture

The pictures of a movie are not inside the movie. Tag 1009 names a texture file, such as `bwa_uitexture_41.dds`. Bytes 2 and 3 of the tag give its kind.

| Kind | Meaning |
| --- | --- |
| 9 | A picture sheet with many small pictures. Only tag 1008 uses it. |
| 0 | A single picture. It is a character itself, and shapes fill themselves with it directly. |

The numbers of sheets and the numbers of characters are counted separately. A sheet and a single picture can therefore have the same number. A reader must not look for the source of a cut among the single pictures.

Across the 448 movies there are 3,283 sheets and 47 single pictures. Every one of the 6,524 cuts refers to a sheet.

The size in tag 1009 is the size that the movie expects. The texture file can have another size, and the cut's rectangle then has to be scaled to it.

### Shared art

A movie can import clips from another movie by their exported names. The galaxy map's main movie imports from five others. Code can also create a clip by its exported name. Such a clip can come from a movie that nothing imports, so a loader that follows only the imports misses it. The small tooltip is an example. The map's code creates it from `bwaui_tooltip`.

An exported name that begins with `__Packages.` holds only code.

### Shapes without a picture

A fill can name the picture number 65535. It means that the fill has no picture, and nothing is drawn.

---

## 2. Time

The whole HUD runs at 30 frames a second, which is the speed of `ui_hud`. A movie that is loaded into it loses its own speed. Art that was made for 24 frames a second therefore plays faster in the game than in an editor.

Code that moves something usually does a fixed share of the work in each frame. The galaxy map covers 10% of the remaining distance per frame. Such a movement has to run 30 times a second, whatever the speed of the game is.

Other animations measure the time in milliseconds. The red flash on the map during combat is one of them.

---

## 3. Clips and timelines

A clip has a timeline with frames. Each frame has a display list, which says what the clip shows and at which depth. The movie stores only the changes from one frame to the next.

- A clip that stays on the list when the timeline moves is the same clip. It keeps its own frame, its variables and its animation.
- A clip that is removed and placed again is a new clip. It starts at its first frame, and everything that code wrote into it is gone.
- A clip with one frame does not animate, but the clips inside it do.
- A playing clip that reaches its last frame goes on with its first one.
- A clip that appears during a frame keeps its first frame until the next one.
- Clips that code creates are above every clip that the timeline places.
- Frame labels do not tell upper and lower case apart.
- Going to a label that does not exist changes nothing. Going to a frame number past the end shows the last frame.

### Code and the timeline

Once code sets a clip's position, scale, size or rotation, the timeline no longer moves that clip. The clip's animation stops there, although its parent's timeline goes on. This rule holds until the clip is removed.

### Art that depends on an animation

The final look of a window can be the last frame of its opening animation. The close view of the galaxy map places a planet's picture at 100%. Its timeline has 13 frames, and the last one shows the picture at 70%. Code that only builds the first frame gives a planet that is too large.

### Position and size

- Scale and opacity are percentages. 100 is the normal value.
- The width and height of a clip are the size of the box around its contents in its parent's space. They change when the contents change.
- Setting the width changes the scale. On a turned clip it changes both scales.
- A text field is placed by the corner of its box. That corner is usually at (-2, -2) in the field's own space and not at (0, 0).
- Setting the size of a text field makes its box larger. It does not stretch its letters.
- A stretched parent does stretch the letters. The game's own text area takes this stretch away in its code and gives the field a larger box instead.

---

## 4. Scripts

The movies use ActionScript 2. The code is in three places.

- **Classes.** Almost all of them are in `ui_hud`. They control the windows.
- **Frame scripts.** They belong to one frame of a clip and run when the clip shows that frame. Most are single steps such as `stop()`.
- **Construct events.** They set the properties of a placed component before the component starts. An icon gets its picture this way.

None of the galaxy map's movies has a button tag. Every button is a normal clip, and a class handles the mouse.

### Frame scripts

- A script does not run while the display lists are still changing. First every playing clip moves by one frame, and then the scripts of the new frames run.
- The exception is a call that goes to a frame. The script of the new frame then runs during the call.
- A script can send its clip to another frame, whose script sends it on. A program needs a limit for this.
- Many decorations start at a random frame with a call such as `gotoAndPlay(random(150) + 1)`. Without this, all the copies of a glow would move together.

The galaxy map's own clips need only a few kinds of step. They are numbers and words, adding, subtracting and multiplying, random numbers, reading and setting properties, `play`, `stop`, and the calls that go to a frame.

### Icon clips

An icon clip has one frame for each icon, with the icon's name as the frame's label. Its construct event sets the property `image` to a label. The clip goes to that frame when it starts.

### Traps in ActionScript 2

These rules matter when the code is read or rewritten.

- The arguments of a call are worked out from the last to the first.
- `a >= b` is stored as "not a < b". When one side is undefined or not a number, `a < b` is not true, so `a >= b` is true. The same holds for `<=`.
- A variable belongs to the whole function, not to the block that declares it.
- Taking a value from an empty stack gives `undefined` and no error.
- Reading a property of something that does not exist gives `undefined` and no error. A window can therefore refer to a clip that its movie lacks, and nothing happens.
- A number has 53 exact bits. An area id has 64, so the game sends ids as text. Code that turns an id into a number damages it.

### Components

The windows use two families of components. They look alike on the screen and work differently.

| | Older components | Newer components |
| --- | --- | --- |
| Used by | The map's places, regions and round buttons | The Exit and Back buttons, scroll bars, lists and text areas |
| States | Frames of a clip inside the button. Each state is one still frame. | Parts of the button's own timeline. The button animates from one state to the next. |
| Link to the movie | The class takes over a clip while the game runs. | The movie registers the clip's exported name with a class. |
| Labels | A text box clip in the button. | A field that the timeline can replace at any change of state. The button has to write its label again. |

---

## 5. Shapes

- **Lines.** A line is never thinner than one pixel on the screen, however small its clip is. The lines of a shape have to be cut again for small scales.
- **Curves.** The curves of a shape have to be cut for the size on the screen. A place on the galaxy map can be several times as large as in its movie.
- **Gradients.** A gradient has 256 steps. It is linear or radial.
- **Pictures.** A picture fill can repeat or stop at its edge, and it can be smooth or not.
- **Mirrored clips.** A scale can be negative. Nine clips of the map are mirrored this way.
- **Clear shapes.** Some shapes are fully clear. They are not drawn, and they still take the mouse. Most buttons use one as their hit area.

### Clips with fixed corners

A clip can have a grid of nine cells. The corners keep their size when the clip is stretched, the edges stretch in one direction, and the middle stretches in both. Panels and scroll bars use this.

- The grid applies to the shapes directly inside the clip. It does not apply to clips and text inside it.
- A shape has to be cut along the grid before it is stretched, because one triangle can cover several cells.
- When the clip is smaller than its four corners, the corners are pressed together.
- Exporters write a grid of one pixel at the clip's corner for a clip that has none. Such a grid has to be ignored.

---

## 6. Colours, blends and masks

Flash blends the stored sRGB values. It does not turn them into linear light first. A renderer that works in linear light gives a different picture wherever something is half transparent. The map is therefore drawn into its own sRGB texture with premultiplied colours, and only the finished picture is turned into linear light.

### Colour changes

Each placement can multiply each colour channel and then add to it. The change works on straight colours, not on premultiplied ones. It is not applied where the picture is empty, or an added colour would fill the whole rectangle.

### Blend modes

The map uses normal, add, multiply, darken and lighten. Add can be done by the graphics card directly. The other three need a copy of what is below.

`above` and `below` are straight colours, and `mixed` is the result of the blend mode for them:

```
colour = above * above.a * (1 - below.a)
       + below * below.a * (1 - above.a)
       + mixed * above.a * below.a
alpha  = above.a + below.a * (1 - above.a)
```

Over an empty background, a blend mode therefore shows the clip as it is.

### When a clip needs its own layer

Most clips can be drawn straight onto the window. A clip has to be drawn into a texture of its own first in these cases:

- It has a filter.
- It has a blend mode and consists of several parts that lie over each other. The parts must become one picture before the blend.

The opacity of a clip does not need a layer. Scaleform multiplies the opacity into each part, so overlapping parts of a half-transparent clip show through each other.

### Masks

A mask is a shape on the display list with a second depth. It cuts everything between its own depth and that second depth.

- Only the mask's shape counts. Its colours do not.
- Masks can lie inside masks.
- A mask without any shape shows nothing of what it cuts.
- The mask also cuts the mouse. A hidden part of a clip takes no clicks.

### Filters

| Filter | Used for |
| --- | --- |
| Blur | Soft light behind panels |
| Drop shadow and glow | Dark edges around text and icons |
| Colour matrix | Greyed and tinted icons |

- A filter's sizes count in the movie's pixels and grow with the window's scale.
- The blur is a box blur that is repeated, once for each step of its quality. The box's two outer pixels count in part when the width is not a whole number.
- The blur rounds down. A wide blur therefore fades out fully at its edge.
- A glow is a drop shadow without a distance.
- A filter reaches beyond its clip. Parts outside the window can still be visible through it.

---

## 7. Text

### Fonts

The movies name the font `SWTOREuro` and contain no letters. The letters are in the shared font movie, `/resources/gfx/fonts/swtor_fonts.gfx`, in a regular and a bold weight. A font in the newer format (DefineFont3) stores its outlines 20 times as finely as an older one.

### The field

- All lengths count in twentieths of a pixel and are rounded to them.
- A field has an empty border of 2 pixels on each side. The size of the text does not include it, so a box that fits a text exactly is 4 pixels larger in each direction.
- A line is as high as its tallest letter or picture. The space between lines comes on top.
- An empty line is as high as the letters that would stand in it.
- A line that is longer than its field starts at the left edge, whatever its alignment is.
- A line breaks after a space or a hyphen. Spaces at the end of a line never push it into the next one. A word that is longer than the line breaks at any letter.
- Text in Chinese, Japanese and Korean breaks between most letters. Some punctuation never starts a line.

### Plain text and markup

A field can hold markup, a small part of HTML. The movie says which fields do. Two rules decide how new words look:

- The size, the colour and the alignment of the field stay when code writes new words.
- In a field with markup, bold letters and extra space between letters come only from the markup. When code writes plain words into such a field, both are lost.

The second rule is easy to miss. The headings and buttons of the galaxy map look bold in an editor and are regular in the game.

These tags have an effect: `b`, `p`, `br`, `font`, `textformat` and `img`. An end tag that does not fit the last open tag does nothing. Names from the game have to be escaped before they go into markup.

### Pictures in text

The tag `<img src='img://...'>` puts a picture into a line. Its address can end in the picture's size, such as `:64,32`. Without a size the picture is 52 pixels wide and high, however large the file is. `width` and `height` set the size it is drawn at. `vspace` moves it up or down, and it counts in the picture's own pixels.

### Shrinking

Some fields make a text smaller when it does not fit. Every line then shrinks by the same factor. The lines keep the places where they broke before. No line becomes lower than 6 pixels.

### Labels

The HUD's label component sizes its field to the text and then places it by the label's alignment. On the galaxy map a label has one of 8 positions around its place. The position decides which side of the text stands at the clip, and which share of the text's height lies above it. The game measures the text without the border of 2 pixels, so placing the field by its whole box moves a label by up to 4 pixels.

---

## 8. The mouse

- The mouse hits a clip where its shapes are. The box around the clip does not count.
- A clear shape takes the mouse, and a hidden clip does not.
- Code can make the mouse go through a clip and everything in it.
- While a button is held down, the pressed part keeps the mouse. Other parts take no notice until the release.
- Moving off a pressed part and back gives the events "drag out" and "drag over" in place of "roll out" and "roll over".
- A release outside the pressed part is an event of its own, and it is not a click.
- After a click, the pointer is still over the same part.

Details of the components:

- A scroll bar's thumb is at least 30 pixels high.
- A click on the track moves by one step and repeats after 200 milliseconds, then every 40 milliseconds. It stops when the thumb reaches the pointer. The owner of the scroll bar decides how large a step is.
- The mouse wheel scrolls in opposite directions over a text and over its scroll bar.

---

## 9. The host and the windows

[`SCALEFORM-INTERFACE-SPEC.md`](SCALEFORM-INTERFACE-SPEC.md) has the full contract. These points explain how the parts work together.

- **Commands** have names that begin with `cmd`. The movie sends them and expects no answer.
- **Questions** have names that begin with `gets`. The movie waits for the answer during the call.
- **Messages** go from the game to the movie. A central hub in the movie passes each one to every listener. The hub gives no answer back.
- **Flat lists.** An answer with several records is one flat list. The movie counts the values itself, so one missing value shifts everything after it.
- **Asking once.** A window asks for its contents when it opens. The game does not send changes to an open galaxy map.
- **Escape.** The game has to know whether a window used the key. A message through the hub cannot tell it. The game therefore calls the HUD's own Escape function directly, and that function returns true when a window used the key.

### States of the HUD

The HUD has a state machine. Normal play is one state and the galaxy map is another. Entering a state hides the other windows and allows only its own.

Each window has a set of bits that names the states it may open in. When a window's set is empty, the window manager refuses to open it. The window then loads no art and asks for no data, and the manager leaves it out of its order for Escape. OpenHero uses this to keep the movie's own galaxy map closed while the rest of the HUD still enters the map state.

### Sizes

The HUD is made for 1920 by 1080. Each window gets the scale `min(width / 1920, height / 1080)`. The HUD's general scale and its tooltips are limited to 100%, so they get smaller on small screens and never larger on large ones. The galaxy map has no limit.

---

## 10. Rebuilding a window

The window can be rebuilt from the player's own files. OpenHero contains none of the game's art. This order worked for the galaxy map.

1. List every movie that the window uses, with the movies they import and the clips that code creates by name.
2. List every kind of art in them: shapes, pictures, gradients, grids, masks, blend modes, filters, text fields and frame scripts. The list decides what the renderer needs.
3. Read the window's classes and write down the rules in plain words. Include the base classes, because much of a button's behaviour is there.
4. Find out what the game sends and what it expects back.
5. Write the art loader, the clips and the renderer first. Write the window's rules on top of them.
6. Draw the window at the size of a picture from the live game and compare the two by their numbers. Compare areas without text first, because small differences between letters hide other errors.
7. Draw it at several screen shapes, such as 4:3, 16:10 and 21:9.

The galaxy map uses 661 characters: 168 pictures, 233 shapes, 238 clips, 18 text fields and 4 fonts. It uses no morph shapes and no focal gradients. Of the clips, 47 have moving parts and 64 have frame scripts.

### Reading the code

Three checks made the reading of the code reliable. They are worth repeating for another window.

- Compare the names, numbers and calls in the readable text with those in the movie. None may be missing.
- Run the readable text and the movie's own steps side by side with made-up values, and compare every read, write and call in order.
- Put errors into the readable text on purpose, and see whether the second check finds them. It found all 245.

---

## 11. Where OpenHero does this

| Code | Work |
| --- | --- |
| `crates/flash_hud/src/convert.rs` | Turns a Scaleform movie into a plain SWF file. |
| `crates/openhero/src/flash/galaxy_map/movie.rs` | Reads the plain SWF files into shapes, clips, text fields and frame scripts. |
| `crates/openhero/src/flash/galaxy_map/stage.rs` | Keeps the clips on the screen, moves the timelines and finds what the mouse hits. |
| `crates/openhero/src/flash/galaxy_map/text.rs` | Lays out and draws text. |
| `crates/openhero/src/flash/galaxy_map/render.rs`, `map.wgsl` | Draws shapes, blends, masks and filters. |
| `crates/openhero/src/flash/galaxy_map/widgets.rs` | Both families of components. |

The first five parts know very little about the map, so another window could use them. They cover only what the map needs. The loader writes a note to the log for everything in a movie that it leaves out.

Converted movies are kept in the cache folder `swf-v3`. The number has to go up whenever the converter writes something different.

---

## 12. Inferences and unknowns

These points are inferred.

1. Kinds 0 and 9 of tag 1009 are the only ones in the movies that were examined. Their meaning follows from how the movies use them.
2. All 80 places of the galaxy map use the same movie for the close view. The game's table names that movie for every place in the installation that was examined.

These points are unknown.

1. The live game shows planets slightly bluer and brighter than the picture file. Nothing in the movies explains it.
2. Scaleform may not put small letters exactly where OpenHero does. Most of the remaining difference between the two pictures is in text.
3. Scaleform may use the transparency of a picture inside a mask. OpenHero uses only the shape. No visible difference was found on the galaxy map.
4. Lines that keep their width in a stretched clip are drawn as lines that stretch.
