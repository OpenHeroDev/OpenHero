# Gamepad menu plan

This plan describes how a player uses every OpenHero menu and window with a gamepad. It is modelled on ConsolePort, the World of Warcraft addon. It covers the menu part of [issue 90](https://github.com/OpenHeroDev/OpenHero/issues/90). The ability bar layout from that issue is a separate piece of work.

No code has been written. The findings come from reading the source of ConsolePort and OpenHero on 2026-12-30. Nothing was tested in either game.

## Licences

OpenHero uses the MIT licence. ConsolePort uses the Artistic License 2.0, and its navigation library, ConsolePortNode, uses the GPL version 2. This plan describes their behaviour in our own words. Nobody should copy or translate their code or use their art.

## How ConsolePort handles menus

1. **Focus appears by itself.** ConsolePort keeps a list of the windows on screen. When a window opens, a pointer appears on one of its buttons. When the last window closes, the pointer goes away and the buttons return to the game.
2. **The D-pad jumps between buttons.** The pointer does not glide across the screen. ConsolePort finds every visible button and picks the best one in the direction pressed. It prefers buttons that are close and well aligned. It looks near the current button first and then in every open window. If nothing fits, it takes the closest button in that general direction.
3. **Four buttons do the work.** By default, A is a left click, X is a right click, B closes the window, and Y opens the extra options of the item or ability.
4. **The game's own windows still do the work.** ConsolePort triggers the normal hover and click of a button. Tooltips and window rules therefore keep working without a second version of each window.
5. **Tooltips name the buttons.** An item's tooltip shows which button equips, uses or sells it, and which button opens its options.
6. **Lists scroll by themselves.** The list moves to keep the selected row in view. A modifier with the D-pad scrolls by hand.
7. **Dragging works.** The player holds A on an item and presses the D-pad to pick it up.
8. **Windows can give hints.** A window can mark a button as ignored, as preferred, or as having its own cancel or options action.
9. **Holding a direction repeats it.** The default delay is 0.125 seconds.
10. **Text has its own keyboard.** The player can choose a radial keyboard or a grid keyboard, and both suggest words.
11. **Common windows are on a ring.** ConsolePort replaces the game menu with a list and a quick access ring.
12. **The pointer hides in combat.** World of Warcraft blocks addons from changing buttons in combat. OpenHero does not have this limit, so this is a choice for us.

## What OpenHero does today

### Screens that already work with a gamepad

| Screen | What works |
| --- | --- |
| Conversations | The D-pad moves between choices, A picks one, and B or Start leaves. |
| The older options screen | The D-pad, A, B and Start work. |
| The older character creator | The D-pad, A, B, the right stick and the triggers work. |
| Lightsaber Workbench | Every main action has a button. The bumpers change tabs and the triggers change sections. |
| Key binding capture in Preferences | A gamepad button can be bound, but the player needs a mouse to reach the row. |

Each of these screens reads the gamepad with its own code.

### Problems found

1. **The Map button does nothing with the SWTOR HUD.** The Classic and Tactical layouts bind Select to the map. The code that opens the map looks only at the keyboard's bindings.
2. **The Inventory action has the same fault.** It also has no default gamepad button.
3. **Most windows have no gamepad action at all.** The character sheet, the mission log and the abilities window open only from the fixed keys C, L and P, or from the mouse.
4. **The game keeps the gamepad while most windows are open.** With the character sheet, inventory, abilities, vendor or Escape window open, the face buttons still use abilities. Only Preferences, character select, text fields and the Lightsaber Workbench stop this.
5. **Character select and the current character creator do not read the gamepad.** A new player cannot reach the game without a mouse or a keyboard.
6. **The launcher does not read the gamepad.**

### Three kinds of window

A gamepad has to press buttons in three different ways, because OpenHero's windows find their clicks in three different ways.

| Kind | Windows | How a click is found today |
| --- | --- | --- |
| Bevy buttons | Preferences with its Addons and menu bar pages, Wardrobe, Lightsaber Workbench, Save Game, Load Game, area picker, enemy spawner, tactical ability selector, character creator, launcher | Bevy marks the button under the mouse as hovered or pressed. |
| Bevy windows with their own mouse code | Character sheet, inventory, Escape menu, abilities, vendor | The window compares the mouse position with its own parts. |
| SWTOR's Flash windows | Mail, world map, galaxy map, mission log, mission rewards, loot, defeat window, codex, collections, crew skills, travel, right-click menus, yes or no questions, and character select | The movie receives mouse moves and clicks. |

OpenHero can already list the visible parts of the Flash movie, with their position, size and whether they can be clicked. The control bridge uses this for automated tests, and it clicks parts by name. The gamepad can use the same route.

## The design

OpenHero gets one shared menu focus, instead of new gamepad code in each window. It has four parts.

### 1. Window list

The window list knows which windows are open and which one is on top. The existing records of Bevy windows and Flash windows supply most of this. The loot window, the defeat window and the mission log are missing from the list of Flash windows that a player clicks in, so they have to be added or reported separately.

A modal window is one that must be answered first, such as a yes or no question. Focus cannot leave it.

### 2. Focus targets

Every window reports its buttons in one common form. A target has an identity, a rectangle, its window, its list if it has one, and the actions it supports.

- Bevy windows get their targets from the button components they already have.
- Flash windows get their targets from the list of movie parts.
- A window can mark a target as ignored, as the first choice, or as having its own cancel or options action.

The identity has to survive a redraw. If an item is sold and the bag redraws, focus stays on the same slot.

### 3. Choosing the next target

Bevy already contains a function that picks the best rectangle in a direction. It uses distance and alignment, as ConsolePort does. It is in the `bevy_input_focus` crate, which OpenHero already compiles as a part of Bevy's UI. OpenHero has to name that crate as a dependency of its own, at the same version and without extra features. An extra feature would rebuild Bevy.

The search runs in this order:

1. The same list or grid.
2. The same window.
3. The other open windows, unless a modal window is open.
4. The closest target in that general direction.

Focus stops at the edge of a grid. It does not wrap around. A window can define its own neighbours where the automatic choice is poor, such as in the ability tree.

### 4. Pressing the target

The menu focus supplies a pointer position and button presses of its own. It does not move the real mouse, because Wayland restricts programs from doing that.

- Bevy buttons are set to hovered or pressed after Bevy's own mouse check has run.
- The five windows with their own mouse code read the shared pointer instead of the real mouse.
- Flash windows receive the same move, press and release messages that the mouse sends.

Every existing rule for buying, selling, equipping and dragging stays where it is.

### Switching between devices

Moving the mouse hides the gamepad focus and shows the mouse cursor. Pressing a gamepad button in a menu does the reverse, and focus returns to the last target. A small mouse movement below a set distance is ignored.

## Buttons in menus

The names are for an Xbox gamepad. The hints show the symbols of the gamepad in use.

| Button | Action |
| --- | --- |
| D-pad | Moves the focus. Holding it repeats the move. |
| A | Left click. |
| Hold A and press the D-pad | Picks up an item or ability. The next press of A puts it down, and B cancels. |
| X | Right click. This equips, uses, buys or sells an item. |
| Y | Opens a short list of options, such as Compare, Split, Destroy or Put on quickbar. |
| B | Goes back one step, in this order: cancels a drag, closes a list or question, closes the window. |
| LB and RB | Previous and next tab. |
| LT and RT | Previous and next page or section. |
| Right stick | Scrolls a list, turns a character preview, or moves and zooms a map. |
| Click the right stick | Turns a free pointer on or off. The right stick then moves the pointer like a mouse. |
| Start | Closes all windows. With no window open, it opens the Escape menu. If a window is open without the focus, it gives the focus back to that window. |

The free pointer is the fallback for anything the focus cannot reach, such as a spot on the galaxy map.

The Lightsaber Workbench keeps its own button layout. Its B, LB and RB already match this table.

## Opening windows

- A press of Start opens the Escape menu.
- Holding Start opens a ring of windows. The ring holds the character sheet, inventory, abilities, mission log, map, companions, mail and Preferences. It can reuse the drawing and stick code of the ability wheel.
- Select opens the map in the Classic and Tactical styles. It keeps switching the camera in the Action style.
- Every window also gets an action that a player can bind to a key or a gamepad button.

## Hints and text

**Hint bar.** A bar at the bottom of the screen shows what the buttons do for the current target. For an item in the bag at a vendor it might read "X Sell, Y Options, B Close". Tooltips show the same buttons. The hints appear only after a gamepad was used last. The bar also stands in the launcher, in a conversation, and in Preferences while it waits for a new binding.

**Focus marker.** The focused target gets a bright border and the window's normal hover effect. OpenHero draws its own marker.

**On-screen keyboard.** Selecting a text field opens a grid keyboard. The D-pad picks a letter, A types it, X deletes, Y adds a space, LB and RB move the text cursor, and Start accepts. The main fields are the character name, search boxes, save names, outfit names, loadout names and mail. Word suggestions are left out of the first version.

## Work phases

By the project's rule, all code is written first, and one build and test round comes at the end.

| Phase | Work | Result |
| --- | --- | --- |
| 1 | Fix the Map and Inventory actions for the gamepad. Add an action for every window. Stop the game from using menu buttons while a window has focus. | A gamepad can open windows without firing abilities. |
| 2 | Build the window list, the focus targets, the direction search, the shared pointer, the repeat timer and the device switch. Add unit tests. | The shared menu focus exists. |
| 3 | Connect the Escape menu, inventory, character sheet, abilities and vendor windows. Add dragging, the options list and automatic scrolling. | The most used windows work. |
| 4 | Connect Preferences, Wardrobe, Save Game, Load Game, both picker windows and the tactical selector. | All of OpenHero's own game windows work. |
| 5 | Trace each Flash window, then connect them. Start with loot, mission rewards, questions, the defeat window, the map and the mission log. Continue with mail, travel, the galaxy map, codex, collections and crew skills. | SWTOR's own windows work. |
| 6 | Connect character select, the character creator and the launcher. Add the on-screen keyboard. | A new player can start without a mouse. |
| 7 | Add the hint bar, tooltip buttons, button symbols, the window ring, the free pointer and the settings. | The feature is easy to learn. |
| 8 | Review the full diff, build, run all tests and check every window in the list above. | A build is ready for the user to try. |

## Settings

The Gamepad page in Preferences gets these options:

- Menu focus on or off.
- Repeat delay and repeat speed.
- Free pointer speed.
- Button symbols as automatic, Xbox, PlayStation, Nintendo or Steam Deck.
- Swap A and B.
- Hint bar on or off.

## Risks

1. **Flash windows are the hardest part.** The list of movie parts stops at 200 entries and 14 levels. It recognises only parts that Flash itself treats as buttons. It does not report whether a part is covered or scrolled out of view. The gamepad needs a version that lists one window at a time, without a limit that cuts off a full window.
2. **Listing movie parts could cost frame time.** The list should be read only when a window opens or changes, and the game should not wait for the answer.
3. **Some windows rebuild their buttons.** A target therefore needs an identity from its content, such as a bag slot, and not from the Bevy entity.
4. **Several systems read the gamepad directly.** Conversations, the older menu, the older creator, the Lightsaber Workbench and combat each read it. One place has to decide who gets each press, or a single press could act twice.
5. **Closing a window with B could also use an ability.** The game must ignore a button until the player lets go of it.

## Tests

- Direction tests use the real layouts of the bag, the ability tree, the vendor and Preferences.
- One test per window checks that the D-pad can reach every target.
- One test checks that no menu press reaches combat, including the press that closes the window.
- One test checks that focus survives a sale, a tab change and a closed window.
- The control bridge gets a command that presses gamepad buttons, so a script can run the full list.

The work is done when a new player can do all of these with only a gamepad: make a character, talk, fight, loot, equip an item, sell an item, change a setting, save and turn in a mission.

## Decisions for the user

1. **Movement while a window is open.** The recommendation is that the left stick keeps moving the character, as in ConsolePort. The D-pad belongs to the window.
2. **Combat that starts while a window is open.** The recommendation is that the window stays open, and the face buttons go back to abilities. Pressing Start gives the focus back to the window. The right stick's click cannot do this, because it already picks or locks a target in combat. Questions and the defeat window keep the focus.
3. **The window ring.** The recommendation is to open it by holding Start, so that no ability button is lost.
