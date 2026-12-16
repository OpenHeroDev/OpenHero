# Cloth, Lekku, and Hair Physics Specification

This specification defines the observable `.clo` asset format and runtime physics simulation contract used for clothing, capes, skirts, hair, and lekku. All of these attachments share the same particle-based cloth simulation pipeline.

## Asset Format

Binary `.clo` files begin with a 16-byte header containing the 4-byte magic `"OLCB"`, a 32-bit version number (`3` or `4`), a 32-bit payload offset (typically `16`), and a 32-bit payload size in bytes. All table offsets stored inside the payload are relative to the start of the payload.

The game's December 2026 update rewrote every cloth file as version `4`. Version 4 has the same header, payload header and tables as version 3, except that each particle record is 40 bytes instead of 36. The first 24 bytes of a particle hold the same fields in both versions. In version 3 the next 12 bytes hold two runtime contact masks and a runtime skeleton bone index. In version 4 those two masks are followed by 4 more bytes that are zero in every shipped file, and the runtime bone index (`-1` on disk) moves to byte `0x24`. Edge tables in version 4 files are sometimes followed by up to 12 bytes of padding before the next table, so a reader must find each table by its stored offset rather than by adding up record sizes.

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
   - **Triangle or particle collision.** LOD 0 and LOD 1 test each cloth triangle against each collider in its bitmask using closest-point distance between the collider support simplex and the triangle's unpinned vertices, pushing out the participating simplex vertices equally by `delta / unique_vertex_count` when penetration is less than the collider radius. LOD 2 and LOD 3 analytically push unpinned particles out of planes, spheres, capsules, and dual capsules.
   - **Particle-radius collision.** Every unpinned entry in the collidable particle list is tested against its collider bitmask using combined radius `particle.radius + collider.radius`, pushing out along the closest-point vector and recording contact bits for the next substep's friction.

### Bone Write-Back

After all substeps finish, every cloth bone with valid `start_particle` and `end_particle` computes `sim_dir = normalize(pos[end] - pos[start])`. For each particle, the solver reads its driven bone's animated model-space rotation. If that particle is a cloth bone's `start_particle`, the solver rotates `rest_dir_local` by the animated bone rotation to obtain `expected_dir`; when `dot(expected_dir, sim_dir) < 0.9999`, it premultiplies the rotation by the shortest-arc rotation from `expected_dir` to `sim_dir`. The bone's final model-space transform is `(new_rot, pos[i])`, which is written back to the skeleton pose in parent-local space.
