# Particle and Animation Optimization Ideas

This document records two ideas for making OpenHero faster. They come from a comparison with the renderer of a third-party SWTOR map viewer on 2026-12-29, when `main` was at commit `2fb8d5e`.

Neither idea has been built. The comparison only read the code of both programs, and nobody has measured how much time either idea would save. Measure first, and build an idea only if the measurement shows a cost worth removing.

The map viewer's archive holds no licence. Do not copy its code. Any implementation has to be written from the descriptions below.

## One shared buffer for particles

### What OpenHero does now

Emitters that look the same are already drawn together as one batch. Each batch has its own data texture and its own material. The function `step_particle_systems` in `crates/viewer_fx/src/fx/particle_sim.rs` changes both of them every frame while the batch is visible. Emitters outside the shared batches do the same with a texture and a material of their own.

Every visible batch therefore costs one texture upload and one material update per frame. The upload covers the whole texture, which has room for at least 64 particles, even when the batch holds only a few.

### What the map viewer does

The map viewer writes the visible particles of all world emitters into one buffer and uploads it once per frame. Each emitter remembers where its particles start and how many there are. It is then drawn from that part of the buffer.

### Proposed change

1. Collect the particles of every visible batch into one shared buffer each frame.
2. Give each batch its start position and its particle count without changing its material.
3. Grow the buffer in large steps, so that it is rarely created again.

### Risks

- The material update also makes the renderer read the batch's sorting position again. Transparent particles are drawn in the wrong order without that, so the new version needs another way to update the position.
- A shader buffer that changes size leaves materials bound to the old buffer. The materials have to be bound again whenever the buffer grows.
- The sky's particles and the slow Z emitters have ordering and scaling rules of their own, which have to keep working.

### How to measure

Record frame times in a large fight with many effects, and count the visible batches. Compare the time spent on texture uploads and material updates before and after the change.

## A shared animation clock for distant characters

### What OpenHero does now

The function `animate_skinned_bodies` in `crates/viewer_bodies/src/lib.rs` lowers the pose rate of characters by their distance from the player.

| Distance from the player | OpenHero |
| :--- | :--- |
| Up to 30 m | Every frame |
| 30 to 60 m | 30 times a second |
| 60 to 80 m | 15 times a second |
| Beyond 80 m | Idle characters stop |

The player, characters in conversations and characters who are speaking in a scene are not slowed down.

Characters can already share a pose. They have to use the same animation set, the same blend weights, the same aim and the same point in the animation. Combat characters and scripted characters each advance their own animation clock, so they rarely reach the same point together. Other characters follow a common clock with eight different starting points, so they share poses more often.

### What the map viewer does

The map viewer updates poses every frame up to 25 metres from the camera. From 25 to 80 metres it rounds the time to steps of one twelfth of a second. All characters use the same steps, so characters with the same outfit at the same point in the same animation share one finished pose. Beyond 80 metres the pose stops.

### Proposed change

1. Give idle combat characters and idle scripted characters beyond 30 metres a common clock.
2. Keep several starting points, as other characters already have, so that a crowd does not move in unison.
3. Update all characters in one distance range on the same steps, instead of counting the time for each character separately.
4. Try a lower rate than 30 times a second between 30 and 60 metres.
5. Return a character to its own clock when it moves, fights, speaks or comes closer. Blend the change so that the pose does not jump.

### Risks

- Low rates can look like stepping, most of all on large characters and through a zoomed camera.
- Characters may move in unison if there are too few starting points.
- Sharing saves only the work of calculating the pose. OpenHero still writes the joints of each character and skins each one on the graphics card.

### How to measure

Start the game with `OPENHERO_ANIM_STATS=1` and stand in a crowded hub. The log line that starts with `anim:` gives the time spent on poses and joints. It also counts the characters with a pose of their own (`own`), the shared poses that were calculated (`shared`) and the characters that reused one (`reused`). The idea is worth building if the pose time is high and few characters reuse a pose.

## Suggested order

Take both measurements before changing any code. The animation measurement needs no new code, so it is the easier one to start with.
