# Reconstructing Crafting, Crew Skills, Gathering Nodes, & Story Mail

> **Status on 29 December 2026: partly built.**
>
> - **Built:** gathering nodes with skill, harvesting and respawn (`crates/viewer_combat/src/combat_input.rs`), and mail with letters and attachments (`crates/swtor_story/src/mail.rs`, `crates/openhero/src/flash/mail_ui.rs`).
> - **Only a library:** schematics, the crafting queue, crew missions and reverse engineering (`crates/swtor_story/src/crafting.rs`, `data/crafting/rules.txt`). Only tests call them, so nobody can craft or send a companion on a mission in the game.

Design plan for reconstructing SWTOR's server-side crafting timers, crew-skill mission tables, gathering node yields/respawns, and post-quest story mail from local `schem.*`, `itm.*`, `plc.*`, and `.stb` client data (Slice 15).

---

## 1. Local Client Data vs. Server-Side Data

### Available Locally in Client `.tor` / GOM Archives
- **Crafting schematics (`schem.*`, `crates/fmt_swtor/src/gom/known.rs:2394`):** `SchematicRecord` definitions (crafted output `itm.*`, required material `itm.*` IDs and quantities, skill category, and difficulty tier).
- **Items & materials (`itm.*`, `known.rs:1805`):** Crafting materials, companion gifts, mods/enhancements, stims/medpacs, armor/weapons, icons, quality tiers, and credit values.
- **Gathering nodes (`plc.*` in `room.dat`):** Scavenging, Archaeology, Bioanalysis, and Slicing placeables already placed at exact coordinates across every planet.
- **Story mail text (`.stb`):** Localized mail subjects and bodies shipped in the client's string tables.

### Server-Side Only (Absent from Client Files)
- Crew-skill mission durations, credit costs, yield tables, and critical-success chances
- Gathering node respawn timers and exact material roll counts
- Reverse-engineering schematic-unlock probabilities
- Server mail delivery triggers (which quest step or companion conversation queues a follow-up letter + attachment)

---

## 2. Reconstruction Model & Code Attachment Points

### A. Crafting & Crew Skills (`crates/swtor_story/src/crafting.rs` + `data/crafting/rules.txt`)
- **Direct crafting (`schem.*`):** Read inputs/outputs directly from `SchematicRecord` (`known.rs:2394`); compute craft time from `(schematic_tier, companion_influence_rank)` using `data/crafting/rules.txt` (with an optional **Instant Craft** toggle for single-player convenience).
- **Crew-skill missions:** Generate mission lists per skill (`Slicing`, `Underworld Trading`, `Diplomacy`, `Treasure Hunting`, `Investigation`, `Scavenging`, `Archaeology`, `Bioanalysis`) and grade (`1..=11`) by bucketing local `itm.*` crafting materials and companion gifts from the shared `ItemCatalog` (`docs/LOOT-TABLES-RECONSTRUCTION-DESIGN.md`).
- **Reverse Engineering:** Configurable unlock probability (`data/crafting/rules.txt`, e.g. `20%` Green → Blue → Purple upgrade chain matched by `SchematicRecord` output family) plus material refund.
- **Persistence:** Store learned schematics, skill levels (`1..=700`), and active companion craft queues in `OPENHERO_SETTINGS/crafting.txt`.

### B. Gathering Nodes (`crates/swtor_story/src/placeables.rs`)
- Identify gathering placeables in `room.dat` by FQN prefix (`plc.gathering.*`, `scavenging`, `archaeology`, `bioanalysis`, `slicing`).
- Interacting (`F` or right-click, or dispatching the active companion) plays a short harvest channel, grants `2–6` grade-matched materials from `ItemCatalog` (based on area level band), hides the node, and respawns it after a configurable timer (`data/crafting/rules.txt`, default `180 s`).

### C. Story Mail (`crates/swtor_story/src/mail.rs`, `OPENHERO_SETTINGS/mail.txt`)
- A mission script's `Send Mail` command delivers its letter once. The client files hold the letters' text, but not which text belongs to which letter name. OpenHero's own list in `data/quests/letters.txt` matches 1,123 letters to their text, and marks 163 of those matches as likely. A letter that is not in the list says that its text is missing.
- Items that a script gives while the bag is full wait in a letter.
- Persist inbox messages and read/claimed status in `OPENHERO_SETTINGS/mail.txt`, accessible at any mailbox placeable (`plc.*mailbox*`) and feeding the Flash HUD mail icon/window.

---

## 3. Interaction with the Optimization Pass (`docs/OPTIMIZATION-AUDIT.md`)

- **`RW-05` (`PINF`/`PBCK` Catalog & `FieldCursor<'a>`) & `OPT-35` (`crates/store`):** Indexing `schem.*` schematics and material `itm.*` records piggybacks on the same one-time `FieldCursor<'a>` scan and `store::Store` cache used by Loot and Wardrobe, adding near-zero startup cost.
- **`OPT-14` (`crates/swtor_story/src/placeables.rs`):** Tagging gathering and mailbox placeables during the single `ParsedArea` pass avoids extra area/room scans.
- **`OPT-05` (`viewer_talk` `.stb` cache):** Sharing cached `.stb` tables keeps story mail text lookups instantaneous.
- **`RW-08` (`main.rs` Split):** Keep crafting timers, gathering respawns, and mail state in `crates/swtor_world/src/{crafting,mail}.rs` + a lightweight plugin rather than `crates/openhero/src/main.rs`.

---

## 4. Suggested Rollout Order

1. **Phase A (pure Rust, unit-testable without SWTOR — after `RW-05`):** Build `SchematicCatalog` from `SchematicRecord` + `ItemCatalog`, add `data/crafting/rules.txt`, and implement `crafting.txt` + `mail.txt` persistence.
2. **Phase B (world interaction):** Wire gathering node harvest/respawn on `plc.*` placeables and mailbox interaction (`plc.*mailbox*`).
3. **Phase C (UI & companion integration):** Connect Crew Skills crafting/mission UI and Mailbox UI to `flash_hud` / native panels, incorporating Companion Influence crit/efficiency bonuses (`docs/COMPANION-COMBAT-ROLES-DESIGN.md`).
