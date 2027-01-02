# Player guide

Controls, settings and addons. To install OpenHero, see the
[README](../README.md#getting-started).

## Controls

Keyboard and mouse and a gamepad work at the same time.

| Classic style (default) | Keyboard and mouse | Gamepad |
|---|---|---|
| Move | W and S move, A and D turn, Q and E strafe | left stick (the further you tilt it, the faster you go, from a walk to a jog to a run) |
| Look | right mouse (the turn keys strafe while it is held) | right stick |
| Sprint (toggle) | Shift | left stick click |
| Walk (toggle) | / | |
| Draw or put away the weapon | Z | |
| Sit | X | |
| Take or leave cover | C | |
| Target yourself | F1 | |
| Swap the focus target and the target | Alt+F | |
| Abilities | 1 to 0, minus and equals (the last one is the interrupt) | A, B, X, Y; hold LT, RT or both for more bars |
| One-button rotation | R | D-pad up |
| Targets | Tab, or left click on an enemy, NPC or interactable | bumpers |
| Interact, or answer a holocomm call | F | |
| Escape menu | Esc | Menu |
| Hide or show the HUD | Alt+Z | |

**Movement keys.** You can choose other keys for turning and strafing under
Movement & Camera on the Key Bindings tab in Preferences. W and S always move
forward and back. In the Action style, Q blocks and E is the key for abilities 7
to 12, so strafing has no key of its own there. The turn keys move you sideways
in the action camera. If you already gave A, D, Q or E another job in an older
version, that key keeps its job, and you have to choose a key for the movement
it would have had.

**Speed with the left stick.** The character starts with a slow walk. As you tilt the
stick further, the walk gets faster, then it becomes a jog, and near the rim it
becomes a run. With Sprint turned on, the run is faster too. The movement keys always
give full speed, unless you turned on the walk with its key.

**First person.** You can look through your character's eyes. Turn on First Person
View on the Camera page of the Addons tab in Preferences, or choose a key for it under
Movement & Camera on the Key Bindings tab. It has no key at first. You see your
character's own body, hands and weapons. The head, the hair, the helmet and the hood
are hidden, but you still see their shadow. In a taxi you look out from the passenger's
seat, also while the character gets in and out. The view turns with the taxi, and you
can still look around. The camera stays outside of a taxi without a seat. It also leaves
the character's head in conversations and when they are defeated.

Two sliders on the same Camera page belong to this view. First Person Field of View
sets how much you see from left to right, between 60 and 110 degrees. First Person Head
Bob sets how much the camera moves with your character's steps. At 0% the camera stays
calm. At 100%, it moves as much as your character's body. You can choose up to 200%, and
it is 50% at first.

**A gamepad in conversations.** The left stick moves a glowing ball in the middle
of the wheel. The reply that it points at lights up, and A takes that reply. The
reply stays lit when you let go of the stick. The D-pad goes from one reply to the
next. When the replies are a list, the ball moves along the list. If a worn stick
moves the ball by itself, raise Gamepad Dead Zone on the Gamepad page of the Addons
tab in Preferences.

**Light and dark side replies.** Some replies give light or dark side points. Each
of them has the sign of its side in front of it. The middle of the wheel shows the
same sign while you point at the reply. The lit piece of the wheel is blue on a
light side reply and red on a dark side reply. On every other reply it has SWTOR's own
light blue. The ball is blue, red or gold, and it fades to a glow while it rests on a
sign.

The User Interface page on the Game tab in Preferences begins with two settings for
replies. Highlight Reply Text turns the words of the selected reply gold. It is off
by default. Light and Dark Side Signs shows the signs, and it is on by default.

**Keys for windows.** Every window of the menu bar can have a key and a gamepad
button, and so can the mail and the ring of windows. Choose them under Menus &
Windows on the Key Bindings tab in Preferences. At first C opens the character
sheet, I and B the inventory, M the map, L the mission log, P the abilities, F9 the
Interface Editor and F10 Preferences.

**Swapping keys.** You can give an action a key or a button that another action
uses. The two actions then swap, so the other action gets the old key, and the
Key Bindings tab tells you so. If there was no old key, the other action loses
its key. A quickbar slot can have A or B only together with another button, such as
LB. By themselves they save or throw away the change of buttons in the ability wheel.

**Press or hold.** A gamepad button can do one thing when you press it and another
when you hold it. When you choose a button on the Key Bindings tab, hold it for half a
second. The game then asks whether you mean a hold or a press. A button for an action
that lasts while you hold it, such as Attack, Block or Sprint, has no room for a second
action.

Button Hold Time, on the Gamepad page of the Addons tab in Preferences, sets how
long you hold a button until its hold starts. You can choose 150 to 350 milliseconds. It
is 350 at first. A shorter press counts as a tap.

**Hiding the HUD.** Alt+Z hides the whole HUD, including nameplates, the
crosshair and mission markers. Press it again to show the HUD. While the HUD is
hidden, it comes back by itself for as long as a window, a menu, the chat box or
a conversation is open. The performance overlay and the circles on the ground
stay. You can choose another key or a gamepad button under Targeting &
Interface on the Key Bindings tab in Preferences.

**Cover.** Snipers and Gunslingers roll to the nearest cover spot within
15 metres when they take cover. Cover spots are places that the game marks, such
as the back of a crate. Your character crouches in place when no spot is near.
Other classes always crouch in place. Moving or jumping ends cover. Cover works in
all three combat styles.

Cover follows SWTOR's own rules for who can see and shoot whom. A character in
cover can be seen at two points, a high one and a low one. At a cover spot these
points are 1.4 metres and 0.5 metres above the ground. For a character who crouches
in place they are 1.65 metres and 0.8 metres above the ground. An enemy can attack
you when one of the two points is in clear view. A crate or a low wall therefore
hides you only when it blocks both points. A standing character is seen at one
point, 1.8 metres above the ground. The same rule decides whether you can attack an
enemy in cover and whether an ally can heal you. An enemy that cannot see you walks
to a place where it can.

Taking cover does not make every character harder to hit. Snipers and Gunslingers
with Hold Position have 20% more defense against ranged attacks while they are in
cover, from every side. Other player characters get no extra defense. Enemies and
companions in cover always have the 20%. The cover spots and these rules are new
and have not been tried in the game yet.

**Action style** adds an action camera, which SWTOR does not have. The enemy at
your crosshair is your target, and SWTOR's own rules decide whether your attack
hits. Turn it on under Combat Style on the Combat page of the Addons tab in
Preferences. This version of the action style is new and has not been tested in
the game yet.

| Action style | Keyboard and mouse | Gamepad |
|---|---|---|
| Attack (hold) | left mouse | RT |
| Block, or aim with a ranged character (hold) | right mouse or Q | LT |
| Abilities 1 to 3 | 1 to 3 | X, Y, B |
| Abilities 4 to 7 | 4 to 7 | RB + X, Y, B or A |
| Abilities 8 to 11 | 8, 9, 0 and minus | LB + X, Y, B or A |
| Ability 12 | equals | RB + D-pad down |
| Abilities 7 to 12 with the left hand | hold E and press 1 to 6 | |
| One-button rotation | R | LB + D-pad up |
| Lock or unlock the target | middle mouse | right stick click |
| Lock the next target | Tab | |
| Take or leave cover | C | D-pad up |
| Jump | Space | A |
| Interact, or answer a holocomm call | F | D-pad down |
| Look over the other shoulder | H | D-pad right |
| Swap bars (Dual 5+1 bar style) | ` | D-pad left |
| Action camera on or off | V | View |
| Free the mouse cursor | B (toggle) or hold left Alt | |

These controls need an extra rule to be on. The next section explains the rules.

| Extra rule | Keyboard and mouse | Gamepad |
|---|---|---|
| Dodge | left Shift | LT + A |
| Bash | left mouse while blocking | LT + RT |
| Break free | G | LT + RT while stunned |
| Combat sprint (hold) | right Shift | left stick click |

Without the Combat Sprint rule, the sprint key turns SWTOR's own Sprint on and
off. Ranged characters cannot block, so they have no button for Bash. They also
have no gamepad button for Break Free. You can give both a key or button of
their own in the controls.

The Action Bar Layout on the Action Style page of the Addons tab in Preferences
has two choices. **Full SWTOR Bars** is the default. Each slot of the quickbar has
its own key then. **ESO Dual 5+1 Bars** splits the same quickbar into two bars.
Slots 1 to 6 are the front bar, and slots 7 to 12 are the back bar. The controls
for abilities 1 to 6 use the bar that is active, and the one-button rotation uses
slot 6 of that bar. The Bar Swap control changes to the other bar. It does nothing
while slots 7 to 12 are empty.

The crosshair shows only in combat. Turn on Always Show Crosshair in Preferences to
see it outside of combat too. While you are stealthed, an eye takes its
place, and the eye also shows out of combat. For Snipers and Gunslingers, a gold
marker on the ground shows the cover spot in the middle of your view. A small
yellow key over the spot names your cover key, and pressing it takes that spot.
The key goes away while you are in cover.

You can use one key for both jobs. Turn on "Interact Key Also Takes Cover" on the
Combat page of the Addons tab in Preferences. The Interact key then takes cover when
you look at a cover spot or are in a fight, and leaves cover when you are in it. It
still uses what your crosshair is on first. The cover key keeps working too.

A small yellow key hangs over the character, corpse or object that the Interact
key would use. That is what your crosshair is on, or else the closest one in
reach. With nothing in reach, the key answers a holocomm call that is waiting,
unless you are in combat.

The action camera lets go of your mouse while a window, a menu or a question is
open. Quit Game and Exit to Main Menu in the Escape menu both ask you first.

### Extra rules of the Action style

SWTOR has none of these rules. Each has its own checkbox on the Action Style
page of the Addons tab in Preferences. The page also has two presets. **Action
camera** turns on Blocking, Dodge Rolls and Free Aim, and is the default. **Action camera
with all extras** turns on every rule except Headshots.

Blocking uses your class's own resource. Rolling, bashing, breaking free and
sprinting cost nothing, but you have to wait before you can do them again.

- **Dodge Rolls:** a roll covers 4.5 metres. Direct attacks miss you for the first
  0.4 seconds. You can roll every 2 seconds. Press the dodge key, or press W, A, S
  or D twice quickly.
- **Blocking:** a melee character who blocks takes 50% of the damage of weapon
  attacks from the front. They take 65% of the damage of instant Force and tech
  attacks aimed at them alone. Blocking within 0.25 seconds before the hit
  lowers either to 25%. A blocked hit costs 10 Force for a Shadow or Assassin,
  30 Force for a Sage or Sorcerer, and 1 Focus or Rage for the other melee
  classes. A hit blocked that quickly costs nothing, and it builds 1 Focus or
  Rage. If you have no Focus or Rage left, you can borrow up to 3 points. The
  next points you gain pay them back. Your block breaks when you can neither pay
  nor borrow. Force and tech attacks with a cast time, their area attacks, and
  attacks on the ground cannot be blocked. Blocking an enemy's heavy blow
  staggers that enemy for 1.5 seconds, unless it is a boss or a champion.
- **One Melee Swing per Click:** a melee character's basic attack makes one swing
  for each click, and that swing deals its own share of the damage. Hold the button
  to make all the swings. An early click counts for the next attack. It is on at
  first.
- **One Shot per Click:** a ranged character's basic attack fires one shot for each
  click, and that shot deals its own share of the damage. Hold the button to keep
  firing. Each shot goes where your crosshair points at that moment. It is off at
  first.
- **Directional Melee Swings:** the movement keys choose which way a lightsaber
  swings in the basic attack, as in Jedi Academy. The blade travels towards the keys
  you hold: D swings from left to right, and W with A cuts down to the lower left.
  W alone, S alone and no key cut straight down. Only the look of the swing
  changes. With One Melee Swing per Click on, the keys choose the swings you click,
  and holding the button plays the rest of the normal attack. It is off at first.
- **Swings Hit Every Enemy:** a melee swing deals its damage to every enemy that
  your weapon touches, and not only to your target. Stuns and the other effects of
  an attack still reach only the target. It works with every melee attack that has
  one target and no cast time. It is off at first.
- **Light and Heavy Attacks:** a tap makes a light attack. Holding the button
  charges a heavy attack that deals up to 160% damage and restores some of your
  class resource.
- **Bash:** attacking while you block bashes an enemy within 3.5 metres. A
  bash interrupts the enemy's cast. You can bash once every 3 seconds.
- **Break Free:** this ends a stun or a knockdown. You cannot be stunned again
  for 4 seconds. You can break free once every 15 seconds.
- **Off Balance:** an enemy is off balance for 5 seconds after you block its heavy
  blow or bash it out of a cast. A full heavy attack then deals 40% more damage
  and knocks it down. This rule needs Light and Heavy Attacks, and it needs
  Blocking or Bash.
- **Combat Sprint:** you run 35% faster while you hold the key, for up to 8
  seconds. You then have to rest for twice as long as you sprinted.
- **Free Aim:** you can attack along your crosshair without a target, or when your
  target is too far away. You can shoot at the sky or the ground. Such an attack
  can hit another enemy or nobody. It still costs its resource and starts its
  cooldown, but it builds nothing when it hits nobody. Leaps and pulls still need
  a target.
- **Aiming Bonus:** ranged and tech attacks get 5% accuracy and 10% critical chance
  while you aim. You move at half speed while aiming.
- **Headshots:** a single-target attack made with the crosshair on the enemy's head
  gets 40% critical chance. Enemies without a head cannot be hit this way.

With a gun in the Action style, your character points the gun at the crosshair, also
up and down, and every shot flies there. If your crosshair is on somebody other than
your target, the shot lands on that body, but your target still takes the damage.
Beams, cones and thrown grenades do not follow the crosshair.

If you already used the Action style before these checkboxes existed, all the
extras except Headshots stay on for you. If you had only Blocking on, Dodge Rolls,
Free Aim and the double tap are turned on once.

### Ability wheel

The ability wheel is an option for all three combat styles. Turn it on under
Ability Wheel on the Combat page of the Addons tab in Preferences. It is off by
default and has not been tested in the game yet.

Hold T to open the wheel, or LB and RB together with a gamepad in the Action
style. Point at an entry with the mouse or the right stick, and let go to use it.
Letting go in the middle uses nothing. The wheel holds the abilities on your
bar first, in the bar's order. The medpacs, stims and adrenals in your
bag follow, then your toggles, such as Stealth, and then your other abilities. A
toggle that is on shows ON. The mouse wheel turns a long ring, and it also picks
between several items of one kind. Grenades are not on the wheel. The game runs
at 25% speed while the wheel is open, and you can turn that off.

While the wheel is turned on, the quick keys use its places and not the
quickbar's. Quick key 1 uses the place at the top, and the numbers go around
clockwise. The wheel does not have to be open for that. A quick key whose place
holds items uses the best item of that kind. The first two quickbars are hidden.
They come back while the Abilities window or the Interface Editor is open.

In the open wheel, the middle shows the name of the ability that you highlight.
Under the name it shows the gamepad button of that ability's quick key. If the
quick key has no gamepad button, or while you use the mouse and the keyboard, it
shows the name of the quick key, such as Quick Key 4. While you highlight
nothing, the middle shows the button that opens the edit mode.

To edit the wheel, open it and click the right stick. With a mouse, click the
mouse wheel. The wheel then stays open without its key.

- Either stick, the D-pad or the mouse choose a place. If one of the sticks drifts, it
  does not disturb the other one. Your character stands still meanwhile.
- X picks up what stands there. Press X at another place to swap the two. With a
  mouse that is the left button.
- A saves the new order, and so does Enter.
- B and Start leave the edit mode without the new order, and so does Escape.
- LB and RB turn a ring that is too long to show every place at once.
- Y changes the gamepad buttons of the quick keys.

Each place shows the gamepad button of its quick key. It shows a number from Q1
to Q12 if that quick key has no gamepad button, or while you use the mouse and
the keyboard. Every loadout keeps its own order.

To change the buttons of the quick keys, press Y in the edit mode. Choose an
ability with a stick, and press the gamepad button that you want for it. If nothing
uses that button yet, the quick key gets it at once. The game asks you first if
another action uses the button already, or if you hold the button for half a second:

- A puts the quick key on a press of the button. If another action had the button, it
  gets the quick key's old one.
- X puts the quick key on a hold of the button. A tap of the button keeps its
  old action. A button for an action that you hold, such as Attack or Block, has
  no room for this.
- B changes nothing.

When you are done, A saves the new buttons, and the Key Bindings tab in Preferences
shows them too. B goes back to the order of the wheel without the new buttons, and
Start leaves the edit mode without them. So neither A nor B can be the button of a
quick key. They can be the button of every other action.

**Tactical style** adds a pause and a line of up to six actions, like *Knights
of the Old Republic*. The rules are still SWTOR's own. Turn it on in the same
place. It is new: the automatic pauses and the party are still to come.

| Tactical style | Keyboard and mouse | Gamepad |
|---|---|---|
| Pause and resume | Space | D-pad left |
| Line up an ability | its usual key or button | its usual button |
| Cancel one action | click it | |
| Cancel the last action | Backspace | LT + D-pad left |
| Move the last action to the front | End | RT + D-pad left |
| Cancel all of them | Alt+Backspace, or Cancel Combat | LT + RT + D-pad left |
| Selector: turn the chosen card | up and down arrows | LT + D-pad up or down |
| Selector: choose a card | left and right arrows | LT + D-pad right |
| Selector: line up what the card shows | G | RT + D-pad right |
| Jump | V | |

The selector stands over your target, with its name and health, while your
target is in view. Its two cards hold your weapon attacks and your Force or
tech powers. A bar over the name shows what the target is casting. It is gold
when an interrupt can stop it, and grey when nothing can.

Three more cards stand in the lower right corner of the screen. They hold your
heals and defences, the medpacs, stims and adrenals in your bag, and your
toggles. Click an arrow or use the mouse wheel to turn a card, and
click its icon to line that up.

Once you use an attack on an enemy, your character goes on using their basic
attack on that enemy while nothing is lined up. The large box shows the basic
attack darkened while they do. A lined-up action goes first. If the enemy
moves away, your character follows until the basic attack reaches them again, so
a blaster keeps its distance and a lightsaber closes in. If you walk away
yourself, your character stays where you stop. Autoattack waits
while you walk, while the enemy is out of range, and while the enemy is under
an effect that damage would break, such as a sleep. It stops when the enemy
dies, when the fight ends, or when you press Cancel Combat. You can turn it off
with Autoattack on the Tactical Style page of the Addons tab in Preferences.

The Tactical style also rearranges the interface. Your own frame is in the lower
left corner, the round minimap is at the top left, and the menu bar is at the
top right. The target's frame and quickbars 1 and 2 are hidden, and the keys of
those quickbars still work. The quickbars come back while the Abilities window
is open. On the Tactical Style page of the Addons tab in Preferences, Show
Quickbars 1 & 2 keeps those bars up, and Swap Lower Corners puts your frame on
the right and the cards on the left. This layout is the default preset of the
Tactical style, and the other styles do not use it. You can choose another preset
for the style, as the section about interface presets explains.

You can turn the camera and change targets while paused. Each action is used on
the target you had when you lined it up. If the enemy is out of reach but within
40 metres, your character walks to them by themselves, so the first action you
line up starts the fight. Your own movement keys take over at any time. An
action that cannot be used for another reason waits up to five seconds and is
then skipped. An action whose target is dead, or whose cooldown has longer than five
seconds left, is skipped at once. The game says why. An ability with a cast time
waits until you stand still. Items used from your bag while paused wait in line
too. A conversation or your
defeat ends the pause. Everything else is played as in SWTOR's own style.

**Steam Deck:** Game Mode uses the controller layout that Steam gives each game,
not the desktop one. If the triggers or the trackpad do not click, open the
game's controller settings in Steam and set one of them to Left Mouse Click. A
tap on the screen should also work as a left click, but this has not been tried
on a Steam Deck yet.

The game shrinks its interface to fit a small screen. On a Steam Deck that made
the text of windows hard to read. Windows that you open and close, such as the
mission log, the map and a vendor's window, are now drawn up to 20% larger there.
A window never grows past the edges of the screen, so the tallest ones grow less.
The action bars, the chat, the tooltips and the character frames keep their size,
because a larger HUD would make some of its parts cover each other. The HUD scale
setting in Preferences changes the size of those parts. You can also give every
window its own size: see "Window size" under Settings.

## Windows with a gamepad

A gamepad can use every window. When a window opens, a marker appears on one of its
buttons, and a bar at the bottom of the screen shows what each button does there.
The bar also appears in conversations, in the launcher, and while Preferences waits
for a new key binding. The table uses the names of an Xbox gamepad. The game shows the
symbols of the gamepad you use.

| Button | In a window |
|---|---|
| D-pad | Moves the marker to the next button. On a slider, left and right change the value. |
| A | Clicks. On an item in your bag or on your character, A picks it up. Move it with the D-pad, and press A again to put it down or B to cancel. To pick up something that A also uses, such as an ability in the Abilities window, hold A and press the D-pad. |
| X | Does what a right click does, such as equipping, using or selling an item. In the loot window, X takes everything and A takes one item. |
| Y | Opens a list of everything you can do with the item or ability. |
| B | Closes the window, or goes one step back. |
| LB and RB | Go to the previous or next tab. |
| LT and RT | Go to the previous or next page. |
| Right stick | Scrolls a list, turns a character, or moves and zooms a map. |
| Right stick click | Turns a free pointer on or off. The right stick then moves it like a mouse. |
| Start | Closes all windows. If no window is open, it opens the Escape menu. |

- **Preferences.** LB and RB go through the pages on the left there, and LT and RT go
  through the tabs at the bottom.
- **Ring of windows.** Hold LB while no window is open, and a ring with eight windows
  opens. Point at one with the D-pad or the right stick, and let go of LB to open it. A
  short press of LB still does what LB is set to. If you press another button with LB,
  the ring does not open. In the action style you hold Start instead of LB, because LB
  is the first button of many combinations there. The Window Ring option on the Gamepad page has two
  settings. With Stay Open, the ring stays on the screen if you let go of the button
  without pointing at a window. You then press A to open one, or B to close the ring.
  With Hold and Release, the ring always closes when you let go of the button. It
  opens the window you point at, or no window if you went back to the middle. With the
  D-pad, you go back to the middle by pressing the opposite direction.
- **Movement.** The left stick keeps moving your character while a window is open.
  The Preferences window stops all movement.
- **Combat.** When a fight starts, an open window stays open and the gamepad goes back
  to your character. Press Start to use the window again. Questions and the defeat
  window keep the gamepad.
- **Typing.** Press A on a text field to open an on-screen keyboard. Start keeps the
  text, and B leaves the field. A gamepad cannot write in the chat.
- **The button of the ring.** The ring of windows can open with another button. Choose
  it in the row Window Ring under Menus & Windows, on the Key Bindings tab in
  Preferences. If the button already does something, it still does that when you tap
  it, and the ring opens when you hold it for the Button Hold Time. If it does nothing
  yet, the ring opens as soon as you press it. A button for an action that you hold,
  such as Attack, Block or Sprint, loses that action. While a window is open, only
  Start, Select and a click of the left stick can open the ring, because the other
  buttons have a use there.
- **Mouse.** Move the mouse at any time to use it instead. The marker comes back when
  you press a button on the gamepad.
- **Button symbols.** The symbols change when you press a button on another gamepad.
  This also works for a gamepad that goes through Steam. A PlayStation gamepad on a
  Steam Deck shows PlayStation symbols, for example. You can choose the symbols
  yourself with Button Symbols on the Gamepad page of the Addons tab.
- **Button names.** The Key Bindings tab, the prompts beside the crosshair and the
  banner of a tactical pause use the names that are on your gamepad.

The Lightsaber Workbench has its own buttons. It shows them on the screen with the
symbols of your gamepad.

## Missions and the world

These follow SWTOR, with a few differences.

- **Story areas.** A green wall at an entrance means that your character may
  enter. A red wall means that they may not enter yet.
- **Full bag.** An item that a mission gives waits in the mailbox if the bag has
  no room for it.
- **Letters.** Characters from the story write to you. Some letters arrive at
  once, and others take between 1 minute and 3 days. The time also passes while
  the game is closed. A letter can hold credits and items. A letter without a
  known text shows its name in a short note.
- **Daily and weekly missions.** You can take them again after their reset at
  12:00 UTC, on the days that the game data gives. The reset does not need the
  game to be running.
- **Failed missions.** Some missions have a time limit or need someone to stay
  alive. A class story mission that fails starts over.
- **Hazards.** Leaving the map, deep water, deadly cold and deadly falls hurt
  your character.

### Leaving conversations and cutscenes

Press Esc to leave a conversation or a cutscene. This undoes the choices you made in it, and you get none of its rewards. Talk to the character again to start it over. If a place started the scene, walk away and come back.

The game does not save during a conversation or a cutscene. It saves when the scene ends. If you close the game during a scene, you continue from before the scene.

## Settings

The first time you reach the character select screen, a window asks how you want to
play. It has two choices. The first is how the game looks:

- **Retail** looks like SWTOR, except that lightsaber blades and blaster bolts are
  round.
- **Enhanced** adds all of the optional effects in the window's list, such as grass
  that lightsabers can cut, foam along the shore, burn marks and dismemberment. It
  can lower your frame rate.

If you have played before, you can also keep your current effects.

The second choice is the combat style, which is Classic, Tactical or Action. The
style you use now is already selected. The Continue button saves both choices.

If you have played before, the Esc key and the B button on a gamepad close the window
and change nothing. Until you answer, the window comes back at every start. You can
change the combat style and each of the effects later on the Addons tab in
Preferences.

**Interface presets.** The game starts with the preset that you used last. In the
Interface Editor you can save over a preset of your own by giving its name again.
Esc or Menu closes the editor and keeps what you changed. Its X gives up what you
did not save. A preset also keeps the HUD scale.

Each combat style can have a preset of its own. Choose it under HUD Layout by
Combat Style, on the Interface page of the Addons tab in Preferences. The game
changes to that preset when you change the combat style. Classic and Action share
the HUD layout profile of the User Interface page until you give them their own.
Tactical starts with one of its two default presets, which are Tactical Default and
Tactical Default Swapped.

To make a preset for a style, play in that style and open the Interface Editor. What
you save or load there becomes the preset of the style if the style already has its
own preset, or if it is Tactical. Otherwise it becomes the preset that the styles
share. If you change a default preset of the Tactical style, the game saves your
changes as a new preset for that style. If you change the combat style while the
editor is open, the interface changes after you close the editor.

If you delete or rename the preset of a style, the style uses its default until the
preset is back. The list in Preferences then shows the name with "(missing)".

Press Esc (Menu on a gamepad) and open Preferences. On the character select
screen, the settings button and the F10 key open the same window. There, the
Testing page dims the options that need a character in the world: the class
loadout, the discipline, the player model, god mode, autoplay, and every test
tool except Reset Controls and Report Issue. Press Esc, the Menu button or the
close button to go back to your characters. The Game tab has the
settings that SWTOR has as well, and the graphics settings. It also has a
**Testing** page, with the class loadout, god mode, the enemy spawner and the
map picker, which loads any area. The Testing page can also restart the Esseles
or the Black Talon as if never played.

**Window size.** The usual size of windows follows the HUD scale. With Own Size
for Windows on the User Interface page of Preferences, all windows get a scale
apart from the HUD's, so that you can have a large HUD with small windows, or
the other way around. No window grows past the edges of the screen. If a window
would be too large after a change of screen, it shrinks until it fits. The
Options menu is the one that Esc or Menu opens, and it always has the usual size.

To give one window a size of its own, turn on Show Window Size Bars on the User
Interface page of Preferences. Every window except the Options menu then shows a
small bar in its top edge, left of the close button. Drag its knob to the right
for a larger window and to the left for a smaller one. The size changes while
you drag, and the window keeps it even after you turn the bars off. The small
notch on the bar marks the window's usual size. With a gamepad, move the marker
up to the bar and press left or right on the D-pad. A window that you sized
with its bar keeps that size when you change Window Scale. Give All Windows the
Same Size takes the sizes from those windows again.

The other settings for features that SWTOR does not have are on the Addons tab.
Installed Addons, the page with your addons, is the last entry in its list. If an
addon has settings of its own, their pages are just above that. These pages come
first:

- **Combat:** the combat style, turning to face your target, the ability wheel,
  learning abilities by level, and the difficulty. A difficulty sets how much
  damage you, your companion and your enemies deal, and you can still move each
  slider yourself. You choose the difficulty and the way to learn abilities in the
  character creator, and every character keeps their own.
- **Camera:** the first person view with its field of view and its head bob, and how
  far to the side and how high the camera stands otherwise. The Classic and Tactical
  styles share one pair of settings for that, and the Action style has its own.
- **Tactical Style:** autoattack, quickbars 1 and 2, and which lower corner your
  frame is in.
- **Action Style:** the presets and extra rules of the Action style, and its
  controls and display.
- **Lightsabers & Blasters:** lightsaber marks, blaster marks, the smear behind a
  fast swing, rounded blades and bolts, the jolt of a body that a bolt hits, and
  dismemberment.
- **Visual Effects:** grass that bends or can be cut, foam along the shore, more
  effect lights, lights on blaster bolts, hiding the green walls of open story
  areas, the beams of light over bodies and chests that hold loot, cloth physics for
  other characters and in conversations, and the strength of the skin's surface
  detail.
- **Interface:** the HUD layout of each combat style, and where subtitles stand, how
  large they are and how dark the box behind them is.
- **Menubar:** which icons the menu bar shows, and in what order.
- **Gamepad:** how fast the stick turns the camera, its dead zone, and how windows
  work with a gamepad. You can set the repeat speed of the D-pad, the speed of the
  free pointer, the button symbols and the hint bar. Button Hold Time sets how long
  you hold a button until its hold starts.
  You can choose what the ring of windows does when you let go of its button. You can
  also swap A and B, or turn the feature off.

### Graphics

The Graphics page has the usual quality options, plus FSR 1.0 and DLSS
upscaling. DLSS needs an NVIDIA RTX card and the Linux build. Other computers
use FSR 1.0 instead. Lightsaber effects, blaster marks and dismemberment are on the
Lightsabers & Blasters page of the Addons tab. Other effects that SWTOR does not have
are on its Visual Effects page. Each option is explained in
[Configuration](CONFIGURATION.md#graphics-settings).

**Blaster marks.** A blaster bolt that hits a character burns a small hole with a
glowing orange rim into the body. A bolt that hits a wall, the floor or an object
burns the same hole there. The rim cools in 3 seconds, and the mark is gone
after 10 seconds. Pistols burn small holes, rifles burn medium ones, and heavy shots
burn large ones. A bare face is burned only by the blow that kills. A bolt that misses, or that the target blocks, deflects, dodges or
resists, leaves no mark on the target. SWTOR does not have these marks. The Blaster Marks option
turns them off.

Dynamic Resolution keeps the game smooth in busy scenes. It lowers the resolution
of the 3D world when the frame rate drops below the target, and raises it again
when the graphics card has time to spare. The 3D world is drawn at 50% to 100% of
the window's width and height, and the interface always stays at full resolution.

1. Set Upscaler to FSR 1.0.
2. Turn on Dynamic Resolution. The game then ignores Upscaling Quality.
3. Choose a Target Frame Rate from 20 to 240, or leave it on Auto. Auto uses your
   frame rate limit. If you have no limit, or the limit is higher than your
   display's refresh rate, Auto uses the refresh rate. A target above your Frame
   Rate Limit counts as the limit. While Vertical Sync is set to On, a target
   above your display's refresh rate counts as the refresh rate. The Mailbox
   setting of Vertical Sync has no such cap for a target you choose.

### Settings folder

Settings are saved as text files in:

- Windows: `%APPDATA%\OpenHero\settings`
- Linux: `~/.local/share/OpenHero/settings`

[Configuration](CONFIGURATION.md) covers demos, tuning files and every
environment variable.

## Launcher

The launcher is a small window that starts the game, updates it and manages
your addons. Open `openhero-launcher.exe` on Windows, or `openhero-launcher` on
Linux. Keep it in the folder that OpenHero was unzipped into. Running the game
with `--launcher` opens the same window.

- **Play** closes the launcher and starts the build named beside the button.
- **Update** downloads the newest build from GitHub. The launcher checks for one
  each time it opens. It keeps the build you used before, so you can pick that
  one again if the new build has a problem. Older downloads are removed.
- **Changelog** lists what is new in the last few builds.
- **Addons** lists your installed addons. The button on each row turns that
  addon on or off. **Open folder** opens the folder that addons go in, and
  **Refresh** reads it again after you change it. The tab is hidden while
  you have no addons. It appears when you put one in the
  [override folder](#addons) and go back to the launcher.

Downloaded builds are kept in a `builds` folder beside the settings folder. An
update never changes the copy of OpenHero that you unzipped yourself.

A copy that you built from source has updates turned off. Play always starts
that copy.

## Addons

Files in the override folder replace the game's own without changing your
install. Remove a file to bring the original back. The folder is:

- Windows: `%APPDATA%\OpenHero\override`
- Linux: `~/.local/share/OpenHero/override`

| Name a file by | Example | Use it when |
|---|---|---|
| File name | `override/x.dds` | Only one game file has that name. |
| Full path | `override/resources/art/.../x.dds` | Several files share the name, or you are adding a new file. |
| Hash | `override/0123456789abcdef.dds` | The file's name is not known. |

A folder with an `addon.txt` inside is an addon package. The Mod Manager in the
Escape menu does not control these yet. Use the [launcher](#launcher), or the
`tor` program that comes with OpenHero (`tor.exe` on Windows):

```bash
./tor addon
```

```bash
./tor addon off <id>
```

```bash
./tor addon on <id>
```

The first lists your addons, and the others turn one off or on from the next
start. `./tor check` reports problems and conflicts. To make an addon, see
[Addons](MODS.md).

## Reporting a crash

If OpenHero crashes or freezes, it writes `crash.txt` or `hang.txt` to the
newest folder under `runs` in the [settings folder](#settings-folder). Include that file when you report a problem.
