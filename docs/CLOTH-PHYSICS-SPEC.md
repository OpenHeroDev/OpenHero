# Cloth, Lekku, and Hair Physics Specification

This specification defines the observable `.clo` asset format and runtime physics simulation contract used for clothing, capes, skirts, hair, and lekku. All of these attachments share the same particle-based cloth simulation pipeline.

## Asset Format

Binary `.clo` files begin with a 16-byte header containing the 4-byte magic `"OLCB"`, a 32-bit version number (`3` or `4`), a 32-bit payload offset (typically `16`), and a 32-bit payload size in bytes. All table offsets stored inside the payload are relative to the start of the payload.

The game's December 2026 update rewrote every cloth file as version `4`. Version 4 has the same header, payload header and tables as version 3, except that each particle record is 40 bytes instead of 36. The first 24 bytes of a particle hold the same fields in both versions. In version 3 the next 12 bytes hold two runtime contact masks and a runtime skeleton bone index. Version 4 inserts a 4-byte float at byte `0x18`, before the two masks, and the runtime bone index (`-1` on disk) moves to byte `0x24`. The float is zero in nearly every shipped file. The cape `chest_invisible_[bt]_med_ge_a138_cape` sets it to `37.5` on two free particles in all eight body types. A value above `0.0001` replaces gravity on that particle with a spring towards its animated bone, and edge projection no longer moves the particle. OpenHero does not read this float yet. Edge tables in version 4 files are sometimes followed by up to 12 bytes of padding before the next table, so a reader must find each table by its stored offset rather than by adding up record sizes.

A census of all 295 version 4 cloth files that the appearance indexes reach, made after the update, found these record sizes from the gaps between table offsets: bone names 32 bytes, cloth bones 96, particles 40, collidable particles 40, edges 28 (plus padding), colliders 64 and triangles 16. No shipped version 4 file has angle constraints or an initial particle position table, so those two record sizes are assumed unchanged from version 3 and are not verified.

The payload header stores the gravity vector, a 32-bit flags mask, a level-of-detail scale value, four squared level-of-detail distance thresholds, eight table counts, and nine table offsets. Bit 0 of the flags mask indicates whether an optional initial particle position table is present. Bit 1 indicates whether custom level-of-detail distances are present.

The eight tables define:

1. **Bone names.** Fixed 32-byte null-terminated ASCII strings, hashed with lowercase 32-bit FNV-1a for bone lookup.
2. **Cloth bones.** Each record stores its rest transform relative to its parent (`bone_to_parent_rot`, `bone_to_parent_trans`), its inverse bind transform (`root_to_bone_rot`, `root_to_bone_trans`), its rest direction vector in local bone space (`rest_dir_local`), its start and end particle indices (`-1` when unused), its own bone name index, and its parent bone name index.
3. **Particles.** Each record stores damping, movement force factor, driven bone name index, inverse simulation weight (`1.0 - sim_weight`), a pinned flag (`inv_sim_weight == 1.0`), a fully simulated flag (`inv_sim_weight == 0.0`), and a bitmask of colliders derived from incident triangles.
4. **Collidable particles.** Each record pairs a particle index with a 32-bit collider bitmask and a particle collision radius.
5. **Edges.** Each record connects two particles (`node1`, `node2`) with a rest length, maximum length (defaulting to `1.25 * rest_length` when non-positive), minimum length, spring strength, and a pin mode (`0` when `node1` is pinned, `2` when both are free, `4` when `node2` is pinned, `5` when both are pinned).
6. **Colliders.** Up to 31 colliders per asset. Each record stores a local rotation quaternion, a local position offset, a primary parent bone name index, an optional secondary parent bone name index for dual capsules, a collider type (`0` = plane, `1` = sphere, `2` = capsule, `3` = dual capsule), a radius, a height, and a friction coefficient.
7. **Angle constraints.** Each record names three particles (`a`, pivot `b`, `c`), a spring strength, a rest half-angle cosine, and distribution weights for `a` and `c` (`0.0`/`1.0` when one end is pinned, `0.5`/`0.5` when both are free).
8. **Triangles.** Each record names three particles and a 32-bit collider bitmask.

## Skeleton Attachment

Cloth bones are appended to the character skeleton after the base skeleton bones. Each cloth bone resolves its parent by lowercase FNV-1a name hash against the base skeleton first and against the cloth bone list second. Its rest pose relative to its parent is `(bone_to_parent_rot, bone_to_parent_trans)`, and its inverse bind pose is `(root_to_bone_rot, root_to_bone_trans)`.

Collider and particle bone lookups also recognize the virtual ground bone name `vfx_groundbone`, which is not present in the `.gr2` skeleton and resolves to the identity transform at the character's feet (`y = 0`).

## Simulation Algorithm

### Level of Detail and Fixed Timestep

The simulator uses a fixed timestep accumulator. Four levels of detail select the substep rate, edge projection iteration count, and collision mode:

- **LOD 0:** `1/64` second substep, `5` distance projection iterations, triangle collision.
- **LOD 1:** `1/32` second substep, `10` distance projection iterations, triangle collision.
- **LOD 2:** `1/64` second substep, `5` distance projection iterations, particle collision.
- **LOD 3:** `1/32` second substep, `10` distance projection iterations, particle collision.

When custom squared distance thresholds are absent, LOD is selected from `lod_scale / camera_distance_sq` against `[0.003, 0.0015, 0.0008]`, disabling simulation below `0.0003`.

### Initialization and Reset

On first update, every particle's current and previous positions are set to its driven bone's model-space position, and every angle constraint recomputes its target half-angle cosine as `cos(0.5 * acos(dot(dir_ba, dir_bc)))` from the initial particle positions.

A reset triggers if the character's world translation changes by more than `0.4` units in one frame, its world rotation changes by more than `1.0` radian in one frame, or accumulated time exceeds `8.0 * fixed_dt`. On reset, every particle position is transformed from its driven bone's previous frame pose into its current frame pose with zero velocity, collider previous transforms are cleared, and accumulated time is set to `fixed_dt + 0.0001`.

### Substep Pipeline

For each fixed substep `k = 1..N` (`t = k / N`), the simulator interpolates the character's world transform and animated skeleton pose from the previous frame to the current frame using linear translation interpolation and spherical rotation interpolation (falling back to normalized linear interpolation when the quaternion dot product exceeds `0.996195`). It then runs three stages in order:

1. **Collider update.** Each collider transforms its local offset and rotation by its parent bone's model-space transform, saving its previous transform and computing its inverse previous transform. Planes generate three triangle support vertices in their local XZ plane and a plane equation along `+Y`. Spheres store one center vertex. Capsules store two segment endpoints along local `+/- height * 0.5` on Y. Dual capsules compute the second endpoint from `parent2`'s model-space transform.
2. **Force accumulation and damped Verlet integration.**
   - **Edge springs.** For each edge, compute `dir = normalize(p2 - p1)` and `dist = min(|p2 - p1|, 1.0)`. Compute `force = (dist - rest_length) * spring_strength * dir` and accumulate onto `node1` and `node2` with weights `(0, -1)` for mode 0, `(1, -1)` for modes 1 through 3, `(1, 0)` for mode 4, and `(0, 0)` for mode 5.
   - **Angle springs.** For each angle constraint with both arms longer than `sqrt(0.0001)`, compute unit arms `vA = normalize(pA - pB)` and `vC = normalize(pC - pB)`, `d = dot(vA, vC)`, perpendicular tangents `tA = normalize(vA * d - vC)` and `tC = normalize(vC * d - vA)`, and bisector `b = normalize((vA + vC) * 0.5)`. Compute `mag = (dot(b, vA) - cos_half_rest_angle) * spring_strength`, and add `tA * (mag * weight_a)` to `pA` and `tC * (mag * weight_c)` to `pC`.
   - **Particle integration.** Pinned particles snap directly to their driven bone's animated model-space position. Free particles compute inertial acceleration from character world movement (`rotate(inv_cur_world_rot, prev_world_pos_of_old - cur_world_pos_of_old) * (4.0 / dt) * movement_force_factor`), add gravity and accumulated spring forces, and apply tangential friction (`-10.0 / dt * collider.friction`) for every collider contacted on the previous substep when `|cur - prev|^2 > 0.0001^2`. The position updates by damped Verlet with `k = 1.0 - damping`: `next = (1.0 + k) * cur - k * prev + accel * dt^2`. Partially simulated particles (`0 < inv_sim_weight < 1`) blend linearly toward their animated bone position by `inv_sim_weight`.
3. **Constraint projection and collision resolution.**
   - **Edge distance projection.** Run `constraint_iters` passes over all edges. When `dist_sq > max_length^2` or `dist_sq < min_length^2`, project by `corr = (p2 - p1) * (1.0 - sqrt(target_sq / dist_sq))` using weights `(0, -1)` for mode 0, `(0.25, -0.75)` for mode 1, `(0.5, -0.5)` for mode 2, `(0.75, -0.25)` for mode 3, `(1, 0)` for mode 4, and `(0, 0)` for mode 5.
   - **Triangle or particle collision.** LOD 0 and LOD 1 test each cloth triangle against the colliders in its bitmask, as described under "Triangle Collision" below. LOD 2 and LOD 3 test each unpinned particle against the colliders in its own bitmask, in collider order. The particle's position is updated after every push, before the next collider is tested. A plane at these levels moves a particle along its normal up to `radius` above the plane.
   - **Particle-radius collision.** Every unpinned entry in the collidable particle list is tested against its collider bitmask using combined radius `particle.radius + collider.radius`, pushing out along the closest-point vector and recording contact bits for the next substep's friction.

### Triangle Collision

Each triangle is resolved in turn, and a push moves the particles at once, so the next triangle sees the new positions. The pinned vertices of a triangle never move and never count as contacts. This matters because the pinned waist row of most skirts and capes sits inside the pelvis, hip and lower back colliders.

1. **Free shape.** The solver copies the positions of the triangle's unpinned vertices. They form a point, a segment or a triangle. A triangle without unpinned vertices is skipped. It also computes the plane through all three vertices, pinned ones included.
2. **Bounding box test.** The solver skips a collider when its bounding box, which includes its radius, does not overlap the box around the free shape.
3. **Plane test.** The solver skips a sphere whose centre is farther than its radius from the triangle's plane. It skips a capsule or dual capsule when both ends of its axis are on the same side of the triangle's plane and both are farther than the radius from it. A triangle with no area has no plane and is skipped for every collider.
4. **Closest points.** The solver finds the closest points of the free shape and of the collider's core. The core is the centre of a sphere, the axis of a capsule, or a triangle in the plane of a plane collider. That triangle has the corners `(0, 0, -0.25)`, `(0.25, 0, 0.25)` and `(-0.25, 0, 0.25)` in the plane's local space.
5. **Rejection.** There is no push when the squared distance between the two points is at or below `2^-23`, which means that the core touches or crosses the free shape. There is also no push when the distance is equal to or greater than the radius.
6. **Push.** The push leads from the core towards the free shape, and its length is `radius - distance`. The vertices of the corner, edge or face that holds the closest point share it equally: a corner takes all of it, both ends of an edge take half each, and the three vertices of a face take a third each. The position of the closest point along the edge does not change the shares. Every vertex that is pushed records the collider's contact bit for friction in the next substep.

All colliders of one triangle are tested against the positions copied in step 1. The pushes from several colliders are therefore added together.

The push also leads away from the plane when the free vertices are below it, unlike at LOD 2 and LOD 3, where a plane always moves particles upwards. The solver treats a plane collider as unbounded, gives the whole push to the free vertex nearest to the plane, and does not reject a cloth triangle that is exactly parallel to the plane, which SWTOR's plane test does. Shipped cloth uses planes only as the ground under long robes.

### Bone Write-Back

After all substeps finish, every cloth bone with valid `start_particle` and `end_particle` computes `sim_dir = normalize(pos[end] - pos[start])`. For each particle, the solver reads its driven bone's animated model-space rotation. If that particle is a cloth bone's `start_particle`, the solver rotates `rest_dir_local` by the animated bone rotation to obtain `expected_dir`; when `dot(expected_dir, sim_dir) < 0.9999`, it premultiplies the rotation by the shortest-arc rotation from `expected_dir` to `sim_dir`. The bone's final model-space transform is `(new_rot, pos[i])`, which is written back to the skeleton pose in parent-local space.
