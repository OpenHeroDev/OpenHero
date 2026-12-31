# Character Assembly, Cloth, Animation, and Audio Contract

This specification defines the observable dynamic character assembly, texture atlasing, cloth physics, skeletal animation, and audio contracts used by Star Wars: The Old Republic.

## Dynamic Character Assembly and Texture Atlasing

- Characters are configured from `.dyc` dynamic model specifications that combine modular body, head, and armor meshes onto a shared skeleton.
- Modular character textures are baked asynchronously into combined body and head texture atlases consumed by the `AtlasBody` and `AtlasHead` rendering shaders (and their matching depth-prepass and shadow-map shaders).
- Attached props and hit volumes track named skeleton bones.

## Cloth Simulation

- Cloth behavior loads from `.clo` constraint and collision definitions attached to dynamic character models.
- Cloth physics steps asynchronously on a dedicated simulation worker thread and can be toggled globally (`DoClothSimulation`) or independently during conversations (`DoClothSimInConversation`).

## Skeletal Animation Resources

- Static and skeletal models use Granny3D `.gr2` meshes and skeletons.
- Character animation state machines load from `.mph` Morpheme networks paired with compressed `.jba` skeletal clip libraries stored under `anim/`.
- Animation networks and compressed clip libraries load asynchronously and notify attached character nodes once ready.
- Discrete clip event tracks in `.mph` libraries encode frame-accurate combat and locomotion triggers declared in `am_humanoid.xml` (`right_weapon_fire`, `right_weapon_hit`, `left_weapon_hit`, `lock_start`, `lock_end`, `right_weapon_swing_start`, `right_weapon_weapon_on`/`off`, `sound_bodyfall_*`, `sound_choke`, `fs_*_toe_walk`/`run`, `land`, and `armor_movement_foley`).
- Combat animation playback covers directional and class-flavored parries, weapon blocks (`cb_*_block_*`, `cb_*_crit_block_*`), ranged and unarmed dodges (`ev_*_dodge_*`), paired lightsaber locks (`cb_saber_lock_{start,loop,end}_{a,b}_right_{1,2}`), three-part incapacitation loops (`dg_incap_*_{start,loop,end}`), knockdowns and get-ups, staggers, cover, and stealth postures.

## Audio Runtime Contract

- The audio engine streams `.bnk` sound banks and `.acb` voice/audio bundles directly from the archive repository through custom asynchronous stream hooks.
- Placed 3D world emitters drive ambient environmental audio, while combat and cutscene visual effects trigger 2D and 3D one-shot sounds.
- Combat appearance scripts (`epp`) gate outcome-specific sounds (such as lightsaber clashes and blaster deflections) using `IfEffResult` and `IfDeathBlow` step conditions so they play only on matching combat outcomes.
- Active lightsaber blades trigger ignition, extinguishing, and distance-attenuated looping hum audio, while paired saberlocks trigger clash impact and looping saberlock audio that stops cleanly when the lock ends or either fighter is incapacitated or defeated.
- Locomotion footsteps, landings, armor foley, bodyfalls, and weapon handling sounds trigger from each clip's discrete event tracks.
- A conversation line in an alien language names a shared voice bank and a sound number. The bank `cnv.alien_vo.bith.m_med` is the file `/resources/bnk2/cnv_alien_vo_bith_m_med.acb`, and it is the same in every game language. Its face animation is in `/resources/alien/fxe/cnv/alien_vo/bith/m_med.fxe`. Of the 24,358 such lines, 24,014 have their sound. The banks of the other 344 are missing or lack it.
- A dual saber swings with both hands and is only a main-hand weapon. The left-hand swing sounds therefore use the main-hand weapon's sound type when there is no off-hand weapon.

## Stowed Weapons

- The table `itmAppearanceDatatable` says where each weapon hangs out of combat. `itmBoneName` names the socket, and `itmOffhandBoneName` names another one for the off hand.
- `socket_saber` and `socket_pistol` stand for a left and a right socket. OpenHero hangs a main-hand saber on the left hip and a main-hand pistol on the right hip. The off hand uses the other side. This choice of sides is an inference.
- `itmStowedOffset`, `itmStowedRotation` (in degrees) and `itmStowedScale` place the weapon in the socket. OpenHero adds the scale to the normal size of 1 and turns the weapon in the order Y, X, Z. Both are inferences.
- A stowed scale of -100 means the weapon is not drawn while it is stowed. This is an inference too.
- Music can be muted globally (`DisableMusic`), and pre-rendered cinematic movies activate the `mixsnapshot_prerendered_cinematic` audio mix snapshot.

## Encounter Music

A fight plays only the music that its own encounter names. An encounter record can name an intro cue, a main cue and a success cue. When it names neither an intro nor a main cue, no combat music plays and the area's music carries on.

### Cues and sound events

- The table `utlHydraMusicEventsTablePrototype` gives each cue its sound event. The key is the 64-bit FNV-1a hash of the cue's name in upper case.
- An entry holds the name of the sound event, a play time in milliseconds and a priority. An entry without a play time plays until something replaces it.
- The event's name often differs from the cue's, so it cannot be built from the cue. The cue `action.highintensity.sithclassthemealt` plays the event `playmusic_action_highintensity_sithclasstheme_alt`, for example.
- A cue does not replace music with a higher priority. The area's own music has a lower priority than every cue.
- When a play time runs out, the music goes silent. The area's music starts again after the delay that its entry in `sndAudioRegionsTablePrototype` holds. That delay is 5 seconds for most areas.

### The course of a fight

1. The intro cue starts with the fight. The main cue starts 3 seconds after it, whether or not the intro is over. Without an intro cue, the main cue starts at once.
2. When the fight is won, the success cue plays, but only if the encounter also names a main cue.
3. When an encounter with a main cue names no success cue, an event for silence plays. It has a play time of 1 second. The area's music then starts again after its delay.

### Tracks within a cue

- An event sets two states in the music bank. The first one chooses a group of music, such as high or low intensity. The second one chooses the playlist within the group. The same second state can lead to another playlist in each group.
- A playlist is a tree of groups and segments, and each item has a number of loops. A loop count of 0 never ends.
- A group plays all its children in order, all of them in a random order, the next one each time the group plays, or a random one each time it plays. A random group passes over the children it played last.

### What OpenHero does differently

- A few success cues have no play time. They would play until something else replaces them. OpenHero lets the current track end, and then the area's music returns.
- A few main cues name an event that the bank does not hold. The fight then has no music. OpenHero also leaves out the silence at the end of such a fight, so the area's music is never interrupted.
- OpenHero decides for itself when a fight is won, because SWTOR's server decides that. A fight is won when a foe of the encounter died or surrendered, and none that fought is back at full health. A lost fight ends in silence. These rules are inferences.
- The tracks of a segment with several tracks play one after another. In the bank some of them overlap.
- The area's own music plays on without the pauses that SWTOR makes between two plays of it.
