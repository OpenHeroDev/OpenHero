# Documentation

Every document in this folder, by what it is for. The [main README](../README.md)
says what OpenHero is and how to install it.

There are three kinds of document:

- **Guides and references** describe OpenHero as it is now, or how SWTOR's own
  data and client behave. They should change together with the code.
- **Plans** describe work before it was done. A note at the top of each says how
  much of it is built.
- **Records** are audits and handoff notes from one date. They are kept for their
  findings and are not updated. Line numbers in them are from that date.

## Playing

- [Player guide](PLAYER-GUIDE.md): controls, settings, the launcher, addons and crash reports.
- [Project status](STATUS.md): what is built, what changed recently and what is left.
- [Configuration](CONFIGURATION.md): graphics options, demos, tuning files and environment variables.
- [How combat and movement work](GAMEPLAY.md): the rules behind the game.
- [Built lightsabers](SABERS.md): the Lightsaber Workbench and its parts.
- [Addons](MODS.md): how to make an addon.

## Developing

- [Development](DEVELOPMENT.md): building, testing, the `tor` command and the crate layout.
- [Design rules](DESIGN.md): the rules the engine follows, and the fifteen slices.
- [References](REFERENCES.md): sources, and checks against real game files.
- [Legal notices](../LEGAL.md) and [third-party notices](../THIRD_PARTY_NOTICES.md).

## References

### The game's data

- [Data status](DATA-STATUS.md): how much of the install OpenHero reads.
- [Unread data](DATA-UNKNOWNS.md): the census of files that nothing read on 2 December 2026.
- [Data notes for the 2 December build](SWTOR-DATA-NOTES-1202.md)
- [Archives, terrain and streaming](ARCHIVES-WORLD-TERRAIN-SPEC.md)
- [HeroScript, game objects and networking](HEROSCRIPT-GOM-NETWORKING-SPEC.md)
- [Server emulator cross-reference](EMULATOR-CROSS-REFERENCE.md)
- [`census/`](census): the raw survey reports.

### Combat and movement

- [Abilities](ABILITIES.md) and [ability packages](ABILITY-PACKAGES.md)
- [Action camera, cover and the ability wheel](ACTION-CAMERA-DESIGN.md)
- [Tactical style](KOTOR-TACTICAL-MODE-DESIGN.md)
- [Movement and combat](MOVEMENT-AND-COMBAT-SPEC.md)
- [Camera, targeting and interaction](CAMERA-AND-INTERACTION-SPEC.md)
- [Lightsaber slash marks and blaster marks](LIGHTSABER-SLASH-MARKS.md)

### Story and world

- [Companions](COMPANIONS.md)
- [Cutscenes and conversations](CUTSCENE-SPEC.md)
- [Hydra scripts](HYDRA-PARITY-SPEC.md)
- [Elevator panels](ELEVATOR-PANELS-SPEC.md)
- [Galaxy map](GALAXY-MAP-SPEC.md)

### Interface

- [HUD](HUD.md), [interface parts](UI-PARTS.md), [menus](UI-MENUS.md) and [settings windows](UI-SETTINGS.md)
- [Custom menus in the game's interface](FLASH-MENU-INJECTION-REFERENCE.md) and [docked Bevy panels](DOCKED-BEVY-PANELS.md)
- [Scaleform interface](SCALEFORM-INTERFACE-SPEC.md) and [interface behaviour](UI-INTERFACE-SPEC.md)
- [Older interface, input and navigation](LEGACY-UI-INPUT-NAV-SPEC.md)

### Graphics, effects and animation

- [Remaining lighting gaps](SWTOR-LIGHTING-PARITY-GAPS.md) and [changes to our copy of Bevy](BEVY-ENGINE-CHANGES-NEEDED.md)
- [Lighting and effects](LIGHTING-AND-VFX-SPEC.md), [lighting maths](SHADER-LIGHTING-MATH-SPEC.md) and [every shader](SHADERS-COMPLETE-SPEC.md)
- [Combat effects](COMBAT-VFX-REFERENCE.md), [effects at run time](VFX-AND-PARTICLES-RUNTIME-SPEC.md), [particles](FX-PARTICLE-SPEC.md) and [lightning](FX-LIGHTNING-SPEC.md)
- [Water](WATER-SPEC.md)
- [Characters, animation and audio](CHARACTER-ANIMATION-AUDIO-SPEC.md), [animation networks](MORPHEME-NETWORK-GRAPH.md) and [cloth](CLOTH-PHYSICS-SPEC.md)

## Plans

- Engine: [Bevy 0.20 migration](BEVY-0.20-MIGRATION-PLAN.json), [performance and graphics](PERFORMANCE-AND-GRAPHICS-IMPLEMENTATION-PLAN.md), [optimization](OPTIMIZATION-PLAN.md), [optimization and issues](OPTIMIZATION-AND-ISSUE-PLAN.md) and [co-op](COOP-NETWORKING-DESIGN.md)
- Combat: [combat parity](combat-parity-plan/README.md), [NPC factions and hostility](NPC-HOSTILITY-AND-FACTION-COMBAT-PLAN.md), [NPC stats](NPC-STATS-RECONSTRUCTION-DESIGN.md) and [progression curves](PROGRESSION-CURVES-DESIGN.md)
- Effects: [effect lifetimes](FX-G1-PLAN.md) and [the script runner](FX-SCRIPT-RUNNER-PLAN.md)
- Companions: [implementation](COMPANION-IMPLEMENTATION-PLAN.md) and [combat roles](COMPANION-COMBAT-ROLES-DESIGN.md)
- Missions and phasing: [mission content](QUEST-PHASING-CONTENT-IMPLEMENTATION-PLAN.md), [phased NPCs and objects](PHASED-NPCS-AND-WORLD-ITEMS-IMPLEMENTATION-PLAN.md), [phases and placeables](QUEST-PHASES-PLACEABLES-DESIGN.md) and [physical phase gates](DIEGETIC-PHASE-GATES-DESIGN.md)
- World and economy: [travel, progression and economy](TRAVEL-PROGRESSION-ECONOMY-IMPLEMENTATION-PLAN.md), [area transitions](AREA-TRANSITIONS-TRAVEL-DESIGN.md), [loot tables](LOOT-TABLES-RECONSTRUCTION-DESIGN.md), [crafting](CRAFTING-CREW-SKILLS-DESIGN.md) and [simulated players](SIMULATED-POPULATION-DESIGN.md)
- Characters: [saves and the legacy](SAVE-ROSTER-LEGACY-DESIGN.md), [the wardrobe](WARDROBE-TRANSMOG-DESIGN.md) and [more customization](ENHANCED-CUSTOMIZATION-DESIGN.md)
- Addons: [modding support](MODDING-SUPPORT-DESIGN.md), [addon code](ADDON-CODE-AND-SCRIPTING-DESIGN.md) and [the menu framework](FLASH-MENU-INJECTION-FRAMEWORK.md)

## Records

- Combat audits: [overview](COMBAT-PARITY-AUDIT.md), [ability execution](COMBAT-AUDIT-ABILITY-EXECUTION.md), [enemy AI and threat](COMBAT-AUDIT-AI-AND-THREAT.md), [auras and crowd control](COMBAT-AUDIT-AURAS-AND-CC.md), [classes and resources](COMBAT-AUDIT-CLASSES-AND-RESOURCES.md), [stats and math](COMBAT-AUDIT-STATS-AND-MATH.md) and [interface, animation and audio](COMBAT-AUDIT-UI-ANIMATION-AUDIO.md)
- Effects: [effects audit](FX-PARITY-AUDIT.md), [combat effects audit](FX-COMBAT-PARITY-AUDIT-2026-12-14.md) and [handoff](FX-PARITY-HANDOFF.md)
- Graphics: [lighting audit](LIGHTING-AUDIT.md), [character rendering audit](CHARACTER-RENDERING-PIPELINE-AUDIT.md) and [shadow rendering audit](SHADOW-RENDER-OPTIMIZATION-AUDIT.md)
- Performance: [optimization audit](OPTIMIZATION-AUDIT.md), [startup and loading](LOADING-OPTIMIZATION.md) and [ideas from kjk](KJK-UPSTREAM-CANDIDATES.md)
- Interface: [HUD census](FLASH-HUD-CENSUS.md), [Flash and Ruffle audit](FLASH-RUFFLE-RELIABILITY-AND-OPTIMIZATION-AUDIT.md) and [interface latency audit](UI-LATENCY-AUDIT.md)
- Content: [hardcoded gameplay audit](HARDCODED-GAMEPLAY-AUDIT.md) and [conversation audit](CUTSCENE-AUDIT.md)
- Handoffs: [combat animation](HANDOFF-COMBAT-ANIMATION.md), [combat parity](HANDOFF-COMBAT-PARITY.md), [creatures](HANDOFF-CREATURES.md), [cutscenes](HANDOFF-CUTSCENES.md) and [playtest bugs](HANDOFF-PLAYTEST-BUGS-2.md)
- Replaced documents: [action mode plan](archive/ACTION-MODE-ESO-PLAN.md), [combat effects handoff](archive/COMBAT-VFX-HANDOFF.md), [interface art handoff](archive/UI-ART-HANDOFF.md) and the [first kjk plan](kjk-swtor-plan.html)

The `.json` files beside the documents are machine-readable versions of the
specifications: [cutscenes](cutscene-spec.json), [lighting and effects](lighting-vfx-spec.json),
[movement and combat](movement-combat-spec.json), [Scaleform](scaleform-interface-spec.json),
[shader effects](shader-effect-contract.json) and [the interface](ui-interface-spec.json).
