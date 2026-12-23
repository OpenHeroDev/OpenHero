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
