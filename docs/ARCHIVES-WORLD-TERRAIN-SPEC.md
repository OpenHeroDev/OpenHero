# Archives, World Streaming, Terrain, Water, and Visibility Culling Contract

This specification defines the observable archive streaming, area binary layout, terrain, water, foliage, and room visibility contracts used by Star Wars: The Old Republic.

## Archive Streaming and Spatial Preloading

- Game assets ship in MYP archive files (v4 through v6) backed by asynchronous 64-bit file I/O and prioritized multi-threaded read queues.
- As the camera moves through an area, a spatial layer grid issues directional cone preloads and radial point preloads to stream upcoming assets before they enter the view frustum.
- Loaded node transforms and property values are cached to avoid repeated archive parsing during area traversal.

## Area and Room Binary Record Categories

- **`area.dat` records.** An area binary contains a header, area settings, asset table entries, room entries, environment lighting schemes, spline paths, waypoints, terrain textures, environment materials, dynamic detail (DYD) textures, and DYD channel color, data, and bounding-box tables.
- **`room.dat` records.** Each room binary contains a header, room settings, placed node entries, node property entries, proxy property entries, and a list of potentially visible neighboring rooms.

## Terrain, Water, and Vegetation

- **Terrain heightmaps.** World terrain streams in chunks from `.hms` heightfield data with `.emt` environment material splats and dynamic detail grass channels. Terrain heightmaps support region locking, chunk prefetching, and thread-safe collision queries.
- **Water.** Water surfaces load from water asset definitions (such as `basewater.wtr`) and submit surface parameters to the renderer as dedicated water proxies.
- **Foliage.** Trees use SpeedTree `.spt` assets with distance-scaled level of detail (`SpeedTreeDistanceScale`).

## Portal and Room Visibility Culling

- Indoor and outdoor areas partition geometry into bounded cells connected by physical portals and regions of influence.
- Visibility culling runs separate passes each frame for the main camera and for shadow-casting lights, using mesh and oriented bounding-box occluders alongside portal traversal.
- **Occluder meshes.** A `.gr2` mesh at level -3 is an occluder. It is never drawn. It marks a volume that nothing can be seen through, in the model's own space, and it is placed with the model. The game uses the first one of a model. Most are plain closed slabs, 1.2 m thick and 100 m wide and high before the placement's scale. 108 of the 184 areas that were read place at least one. Tython places 195, and 187 of them are the plain slab. The game tests each object's box against all occluders in view together, in a buffer of 160 by 120 cells, in the same frame. An object hidden from the camera still casts its shadow.
- **OpenHero's version.** OpenHero (`swtor_world::occluder_walls`) fills a cell only when a shape covers it whole, so it hides less than the game does. It ignores a shape that the camera is inside or within 0.3 m of. From outdoors it uses only the outdoor rooms' shapes. From indoors it uses the shapes of the rooms in sight. `OPENHERO_OCCLUSION=0` turns it off.
