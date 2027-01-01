# Cutscene and Conversation Runtime Specification

This specification describes the observable cinematic mode, camera interpolation, depth of field, hologram rendering, facial animation blending, stage asset, and pre-rendered video behaviors that OpenHero implements for Star Wars: The Old Republic conversations and cutscenes. Its machine-readable companion lives in [cutscene-spec.json](file:///run/media/system/HD2/working%20files/OpenHero/docs/cutscene-spec.json).

## Runtime Architecture Split

Conversation flow, branching, condition evaluation, and timeline action scheduling live in game scripts and data records rather than in the core engine runtime. The engine provides the low-level primitives that scripts drive during a cutscene. Those primitives cover cinematic lighting, conversation depth of field, timed camera moves and pans, hologram rendering, skeletal facial animation blending, stage markers, character posture inputs, and pre-rendered Bink video playback.

## Cinematic Mode and Lighting

### Entering and Exiting Cinematic Mode

Entering cinematic mode switches the renderer into its cinematic lighting and shadow state, enables conversation depth of field when permitted by graphics settings, and transitions world effect and visibility buckets into cinematic mode. Leaving cinematic mode turns off conversation depth of field, restores normal cloth simulation (`DoClothSimulation` set to `true`), restores non-cinematic lighting state, and resets the runtime cinematic light override to `(-30.0, 40.0, 100.0, true)`.

Conversation cloth simulation is controlled separately by `DoClothSimInConversation`.

### Default Cinematic Lighting Rig

The cinematic lighting rig combines a camera-relative directional key light with an angled ambient fill tint and self-shadowing. The table below lists the ten configuration keys and their default values.

| Configuration Key | Type | Default Value | Purpose |
| --- | --- | --- | --- |
| `CinematicSelfShadow` | `bool` | `true` | Enables character self-shadowing during cutscenes. |
| `CinematicAmbientRed` | `f32` | `0.19` | Red channel of the cinematic ambient fill color. |
| `CinematicAmbientGreen` | `f32` | `0.19` | Green channel of the cinematic ambient fill color. |
| `CinematicAmbientBlue` | `f32` | `0.22` | Blue channel of the cinematic ambient fill color. |
| `CinematicAmbientHorizontal` | `f32` | `-30.0` | Horizontal angle in degrees for cinematic ambient fill. |
| `CinematicAmbientVertical` | `f32` | `-15.0` | Vertical angle in degrees for cinematic ambient fill. |
| `CinematicUseDirectionalLight` | `f32` | `1.0` | Enables the camera-relative cinematic directional key light. |
| `CinematicDirectionalHorizontal` | `f32` | `50.0` | Horizontal angle in degrees for the directional key light. |
| `CinematicDirectionalVertical` | `f32` | `45.0` | Vertical angle in degrees for the directional key light. |
| `CinematicDirectionalIntensity` | `f32` | `1.0` | Intensity multiplier for the directional key light. |

Runtime lighting overrides accept `(horizontal_angle, vertical_angle, distance_or_scale, enabled)`. The renderer multiplies the third float argument by `10.0` before storing the override, which matches the exit-cinematic reset value `(-30.0, 40.0, 100.0, true)`.

## Conversation Depth of Field

Conversation depth of field is gated by `Graphics_ConversationDepthOfField` and `AllowDepthOfField`. When active, the post-processing pipeline accepts smooth target transitions for both focus depth and blur range.

- **Range parameters.** Accepts `(near_range, far_range, blur_max, transition_time)`. The renderer clamps `near_range`, `far_range`, and `transition_time` to a minimum of `0.0`, and clamps `blur_max` to the range `0.1` through `0.935`. When `transition_time` is `0.0` or less, the current range values snap immediately to the new targets.
- **Focus depth.** Accepts `(focus_depth, transition_time)`. The renderer clamps `transition_time` to a minimum of `0.0`, and snaps the current focus depth immediately when `transition_time` is `0.0` or less.
- **Falloff.** A pixel nearer than the focus depth reaches full blur at `near_range` in front of it, and a pixel farther away reaches full blur at `far_range` behind it. Both ramps are linear, and `blur_max` scales the result. The sky is always blurred by `blur_max`.
- **Stage cameras.** Each camera on a stage stores its own near range, far range, focus depth, strongest blur and transition time. Distances are in units of ten metres. A camera that stores none of them counts as five zeros. The renderer raises the blur to `0.1`, so the whole picture gets the weakest blur. The camera does not keep the focus of the camera before it.
- **Automatic cameras.** The game holds 44 `cam.auto.*` templates with the same fields. Their names give the kind of shot and, for three of the five kinds, the metres between the two actors. How the game picks a template is not known. OpenHero takes the one the stage names for that kind of shot and for the marks the two actors stand on. Without one, it takes the template made for the nearest distance.
- **Focus of an automatic shot.** OpenHero uses the near range, far range and blur of the template, and works out the focus depth itself. It focuses 10 centimetres in front of the head bone of the actor the shot is of. This is an inference. OpenHero places automatic cameras by the conversation camera table, and those cameras stand at other distances than the templates do. A template with a near range of `0.0` gets a range that reaches to the camera, so that the front of the face stays sharp.
- **First shot.** A line that is spoken before any camera is set gets an automatic over-the-shoulder shot, with the focus described above.
- **Drawing.** OpenHero blurs more finely than the game does. The game mixes the sharp picture with two small blurred ones. OpenHero first makes a picture of half the size and builds the two small ones from it. A pixel shows the sharp and the half-size picture up to a blur of `0.25`, the half-size and the first small picture up to `0.5`, and both small pictures above that. The two small pictures spread a point as far as the game's do. A blur below `0.5` is weaker than the game's, because the half-size picture is less soft than the game's first small one.
- **Player option.** OpenHero offers the Conversation Depth of Field option, which is on by default. Conversations, character select and the character creator use it.
- **Focus visualization.** An optional debug toggle visualizes the in-focus depth band.

## Actor Sizes

- **An NPC's own size.** An NPC is drawn at the size in the first look of its record times the size of its species. The species sizes are in `chrSpeciesScalePrototype`. A look that stores `0` counts as 1. The size is the same in the world and in a conversation.
- **Stage marks.** An actor mark stores the body type and the size of the actor the stage was made for. The stage's cameras aim at the head of an actor of that size. Commander Narlock's mark and record both say 1.1.
- **Changes of size.** `Scale Actor` and the size of a holocall role multiply the actor's own size.

## Automatic Cameras

- **Head heights.** The camera table places a shot from the head of each actor. OpenHero measures the head of every speaker and cast member on the body itself.
- **Who is filmed.** An `auto.<TYPE>` shot is of the one speaking. When the action names another actor, the shot is of that actor, and the one speaking becomes the partner.
- **Reactions.** A `reaction.<TYPE>` shot is of the one listening when the stage has a camera of that type for the two marks. Otherwise it is of the one speaking.
- **Speakers without a record.** A speaker the install has no record of gets their name from the conversation's cast list, because a record's id is a hash of its name. The only speaker still without a name in a conversation is the main NPC, unless the main NPC has lines under its own name.
- **Missing actors.** OpenHero keeps the shot before when it does not know where the one to be filmed stands. Without a shot to keep, it films the player.
- **Position overrides.** `overridePositionX`, `Y` and `Z` move a camera along the axes of its stage, in units of ten metres.

## Camera Interpolation and Easing Curves

Timed cutscene camera transitions support four completion events (`OnCameraMoveToDone`, `OnCameraPanDone`, `OnCameraZoomDone`, and `OnCameraLookAtNextDone`).

### Timed Position Moves

A camera position move interpolates from `start_pos` to `end_pos` over `[start_time, end_time]` using normalized progress `t = (now - start_time) / (end_time - start_time)` evaluated through one of the eight easing curves below. When `now` reaches `end_time`, the camera snaps to `end_pos` and fires `OnCameraMoveToDone`.

### Incremental Camera Pans

Timed camera pans apply rotation incrementally rather than overwriting absolute orientation each frame. While `progress < 1.0`, the camera advances `step = clamp(dt / duration, 0.0, 1.0)` and `next_progress = min(progress + step, 1.0)`. It evaluates the easing curve at both `next_progress` and `progress`, takes their difference `delta_weight = curve(next_progress) - curve(progress)`, multiplies the total `(pitch, yaw, roll)` delta by `delta_weight`, and applies that incremental rotation in either local or world space. When `progress` reaches `1.0`, the camera fires `OnCameraPanDone`.

In free-look and orbit camera modes, camera pitch is clamped to `[-pi/2, +pi/2]` (`-1.5707964` to `+1.5707964` radians).

### Easing Curve Formulas

Camera and timeline vector interpolation supports eight curve modes, where `t` is normalized time in `[0.0, 1.0]` and `u = 1.0 - t`.

| Curve Index | Curve Name | Formula |
| --- | --- | --- |
| `0` | `LINEAR` | `start + (end - start) * t` |
| `1` | `HOLD` | `start` (also used as out-of-range fallback) |
| `2` | `EASE_OUT` | `end + (start - end) * u^3` (cubic ease-out) |
| `3` | `EASE_IN` | `start + (end - start) * t^3` (cubic ease-in) |
| `4` | `SMOOTH` | `start * u^3 + start * 3*u^2*t + end * 3*u*t^2 + end * t^3` (cubic smoothstep `3t^2 - 2t^3`) |
| `5` | `TWIST` | `start * u^3 + end * 3*u^2*t + start * 3*u*t^2 + end * t^3` (swapped cubic Bezier) |
| `6` | `INV_SQUARE` | `end + (start - end) * u^2` (quadratic ease-out) |
| `7` | `SQUARE` | `start + (end - start) * t^2` (quadratic ease-in) |

### Zoom and Look-At Target Interpolation

- **Timed zoom.** Zoom transitions store a start zoom level, target zoom level, start time, end time, and easing curve index. Each frame computes normalized progress `t = (now - startTime) / (endTime - startTime)` and evaluates the scalar easing curve; when `now >= endTime`, zoom snaps to the target level and fires `OnCameraZoomDone`.
- **Look-at transitions.** Look-at transitions interpolate the 3D world-space target point rather than slerping camera orientation directly. Both the previous target and next target are resolved from their optional attached node plus local offset, and each frame evaluates the 3D vector easing curve between the two points until `now >= endTime`, when `OnCameraLookAtNextDone` fires.

### Depth-of-Field Shader Math

- **Focus-to-alpha pass.** Samples scene depth at the pixel center, computes `delta = depth - focusDepth`, evaluates `near = saturate(delta * nearScale)` and `far = saturate(delta * farScale)`, and outputs `blur = (near + far) * blurMax`.
- **Bokeh blur pass.** Evaluates a 7-tap depth-weighted blur (one center sample plus six offset taps). Each sample is weighted by `lumWeight * cocWeight`, where `lumWeight = (0.5 * (r + g + b) + 0.5)^2` (with the center tap scaled by `3.0603`) and `cocWeight = (saturate(tapCoC / centerCoC - 0.75) * 4.0 + 0.01)^2` so sharp foreground silhouettes do not bleed into blurred backgrounds.

## Hologram and Force Ghost Rendering Contracts

An actor of a conversation is a hologram when its stage group gives it a holocall role other than `Non-Holocom`. All holograms of a scene share one look. They start with the projector look of the `Holo` material. The timeline action `Change Hologram Mode` switches all of them to the Force ghost look when its argument is `Force Ghost(Light)`, `Force Ghost(Neutral)`, `Force Ghost(Dark)` or `Force Ghost(Manual)`. `Force Ghost(Previous)` takes up the last Force ghost look again. Any other argument, and the end of the conversation, brings the projector look back. The action makes nobody a hologram, and the actor it names does not matter. Only the manual look reads the action's `Red`, `Green`, `Blue`, `ForceGhostBlend`, `Transparency`, `GaussianSigma` and `KernelSample` parameters. The fixed looks are:

| Look | Colour | Blend | Transparency | Sigma | Samples |
|---|---|---|---|---|---|
| Light, and the default of each manual parameter | `0.3294, 0.5, 1.0` | `0.35` | `0.8` | `7` | `31` |
| Neutral | `0.4706, 0.4706, 0.4706` | `0.5` | `0.5` | `7` | `31` |
| Dark | `0.4706, 0.1098, 0.0471` | `0.3` | `0.75` | `7` | `31` |

A speaker who is a hologram gets the hologram voice effect, except one whose role is `Force Ghost`.

### Holograms and Ghosts Outside Conversations

A hologram or a ghost that stands in the world is not drawn with the `Holo` material. It keeps its own materials, and an effect paints additive light on its body. The effect comes from one of these sources:

- **A passive ability.** An ability in any package of the NPC (its class package, its own package or its listed packages) holds an appearance script for as long as the passive is on. Shock collars, handcuffs and holographic instruments work the same way. An effect record that another record of the ability calls, that has a duration, or that asks for a condition does not belong to this constant look.
- **The idle package of the placed spawner.** Packages such as `_Stand_Talk_Holo` or `Apply_Holo_Filter_No_Animation` name the appearance script.
- **The spawner's script.** Its `On Spawn` event has the NPC use an ability on itself, such as `abl.world_design.cinematic.appear_as_holo`.
- **The NPC's own appearance**, when its materials are already transparent.

The projectors of these effects set `_fxProjectOnCaster` and none of the flags for objects, terrain or characters. They hang from a helper node and paint every piece of the caster's body from their own box. OpenHero stops these looks while a conversation draws the same NPC as a hologram or a Force ghost.

The `Holo` material uses `DiffuseMap`, `projectorColor` (default `1, 1, 1, 1`), four indexed hue ramp colors (`projectorHue0` through `projectorHue3`), a scanline color, and the light ramp texture `/art/lights/holo_lightramp_v04`.

- **Hologram capture.** The actor is drawn with its own lit materials into a separate picture with its own depth, so only its nearest surface shows. The hologram math below runs on that picture, which is then laid over the scene and depth tested against it.
- **Hologram pixel math.** Two vertical sine waves driven by screen Y and shader clock create intermittent horizontal UV glitch jitter and bright scanline band flashes. Pixels with average RGB below `0.0001` are discarded, output alpha is scaled by `0.6`, silhouette edge pixels (adjacent to zero-alpha horizontal neighbors) are boosted by `3.0`, luminance `max(r, g, b)` is mapped across three bands (`[0, 1/3]`, `[1/3, 2/3]`, `[2/3, 1]`) through `projectorHue3` to `projectorHue0`, and screen-space scanlines `w = 2.0 * pow(abs(sin(screenY * 0.5)), power)` blend `0.5 * diffuse + 0.5 * w * holoColor` into the main target plus a bloom-scaled copy into the bloom target.
- **Force Ghost shader controls.** Force Ghost rendering exposes five parameters: a 4-component hue color, blend control (`float`), transparency (`float`), Gaussian blur sigma (`float`, truncated to a whole number), and Gaussian kernel sample count (`int`, clamped to `1` through `31`). The composite shader adds a blurred aura pass to the character color (substituting the Force Ghost hue where character alpha is zero), clamps output alpha to the configured transparency limit, and outputs a bloom-scaled copy.

### Default Hologram Color Ramp

When no custom hologram palette is specified, the renderer loads the following five default RGBA colors.

| Slot | Shader Uniform | Default RGBA Float | Equivalent 8-bit RGB |
| --- | --- | --- | --- |
| `0` | `projectorHue0` | `(0.129412, 0.937255, 0.976471, 1.0)` | `(33, 239, 249)` |
| `1` | `projectorHue1` | `(0.203922, 0.627451, 0.792157, 1.0)` | `(52, 160, 202)` |
| `2` | `projectorHue2` | `(0.168627, 0.274510, 0.486275, 1.0)` | `(43, 70, 124)` |
| `3` | `projectorHue3` | `(0.011765, 0.023529, 0.047059, 1.0)` | `(3, 6, 12)` |
| Scanline | Scanline color | `(0.129412, 0.129412, 0.129412, 1.0)` | `(33, 33, 33)` |

Custom hologram palettes supply five RGB colors (`w = 0.0`): indices `0` through `3` for the four hue stops and a fifth color for scanlines.

## Facial Animation and Lip-Sync Blending

Facial animation and lip-sync clips are driven by FaceFX actor and animation set assets bound to a character's Granny skeleton by matching bone names.

1. **Fade-in ramp.** When a facial animation starts, its blend weight ramps linearly from `0.0` to `1.0` at `4.0` per second (`0.25`-second fade-in), clamped to `1.0`.
2. **Per-bone blending.** For every mapped facial bone each frame, the engine evaluates the FaceFX local bone transform, performs shortest-arc quaternion spherical linear interpolation (SLERP) with the character's animated bone rotation using the current blend weight, composes the result with the bone's base quaternion, and blends translation and scale onto the skeletal pose.

## Stages, Posture Inputs, and Pre-Rendered Videos

### World Stages and Offscreen Virtual Stages

World conversation stages use stage mark placements (such as actor marks `NPC1` and `NPC2`, camera marks, and light marks) and placeholder staging meshes under `/engine/staging/` (`engine_staging_human_01.gr2` through `_05.gr2`, `engine_staging_camera.gr2`, and `engine_staging_pointlight.gr2`). Offscreen UI viewports (such as character previews and icon rendering) use a separate virtual-stage render-target system with its own camera, node membership list, and optional bone-attached camera support.

### Character Posture Inputs

Conversation posture overrides drive the character animation graph through two posture inputs: `input_Posture` for the active posture and `input_OverridePosture` for temporary overrides.

### Pre-Rendered Bink Videos

Pre-rendered cinematic movies resolve paths under `\Movies\` and `\Movies\shared\`. Before starting video playback, the client activates the audio mix snapshot `mixsnapshot_prerendered_cinematic` and passes the current movie volume to the video player.

## Leaving and Saving

A conversation and a cutscene are both a "scene" here. A scene begins just before the first thing it changes, which is often the greeting of the character the player talks to. It ends when its last line has played and everything it leads to has been done.

### Saving During a Scene

- No character progress is written to disk while a scene is open. `Game::saves_held` is the one place that decides this.
- Saving is also held while a class story's opening scene waits for its cast. A character file that names an area would keep that scene from ever playing again.
- A save that is asked for during a scene is only noted. It is written once the scene has ended.
- Closing the program during a scene therefore leaves the files as they were before the scene.
- The save menu refuses to save during a scene.

### Leaving a Scene

Escape and the gamepad's leave button leave a scene part way. The player drops out, and what the scene changed is undone.

- The quest log goes back to how it was before the scene. It holds the missions, their variables, the alignment, the companions and their influence.
- Mission rewards, items, currencies, credits, codex entries, titles, unlocks and letters from the scene are not given. They are only given when a scene ends.
- The scene's scripts and timers stop. Scripts and timers from before the scene keep running.
- Characters, objects and doors that the scene's scripts showed, hid, opened or locked go back to how they were.
- A player whom the scene's scripts moved within the area stands where they stood before.

Chat lines, sounds, experience from fighting and the paths of walking characters are not undone.

### Starting a Scene Again

- A conversation with a character starts again when the player talks to them again.
- A scene that a place starts begins again when the player has left the place and comes back. It does not start again while they still stand there.
- A class story's opening scene starts again when the player talks to its character, or when a character without a saved area is played.

### Phase Scripts

A phase script's "On Spinup" event runs when a phase opens for the player. The mission variables it sets are set once the player is inside the phase. Loading a character outside the phase does not set them.
