# Optional Enhanced Character Customization Design

> **Status on 29 December 2026: a small part is built.** The character creator has a Near-Human species and beards for Zabrak and Mirialan characters (`crates/swtor_world/src/creator.rs`). They are always on. The other alien heads still share one Alien choice. There are no tiers, no `OPENHERO_CUSTOMIZATION_TIER` setting and no body morphing.

Design plan for an optional, opt-in three-tier expansion of OpenHero's character creator (`crates/swtor_world/src/creator.rs`, `crates/viewer_bodies`, and `character.look`) that lifts arbitrary SWTOR species locks, promotes NPC alien heads into distinct playable species (plus a **Near-Human** aggregate), and adds cutscene-safe **STO-style body morphing**.

---

## 1. Opt-In Controls & Three-Tier Scope

Selectable in Options / Character Creator (`OPENHERO_CUSTOMIZATION_TIER=vanilla|1|2|3`, parsed once in `Config`, `OPT-06`):

- **`vanilla`:** Standard SWTOR species/part restrictions (default behavior).
- **Tier 1 — Unlocked Cross-Species Features:**
  - **Beards (`Part::FacialHair`):** Enabled on every species whose head topology supports `Part::Hair` (e.g., Chiss, Mirialan, Miraluka, Sith Pureblood, Zabrak, Rattataki, Cathar where compatible), relaxing `Catalog::options`'s strict species-tag filter.
  - **Cybernetics (`Part::Cybernetics`):** Enabled on every species whose head mesh/UV layout fits the facial-hair-indexed implant meshes (rather than restricting implants to a separate Cyborg species).
  - **Eyebrows & Complexions (`Part::Complexion`, `Part::FacePaint`):** Allow human/shared complexion and eyebrow overlays on species that share the base humanoid face UV map (e.g., giving Zabraks eyebrows, expanding cosmetic/scar layers across compatible races).
- **Tier 2 — Playable Alien Species & "Near-Human" Aggregate:**
  - **Distinct Alien Species:** Split the current catch-all `Species { label: "Alien" }` bucket (`crates/swtor_world/src/creator.rs:148-152`) into distinct species entries auto-grouped from `head/index.xml` prefixes (e.g., **Devaronian** — which has extensive head alternates — **Rodian**, **Kel Dor**, **Weequay**, **Nikto**, **Gran**, **Mon Calamari**, **Duros**, **Kaleesh**, **Voss**, **Chagrian**, etc.).
  - **Per-Species Capability Filtering:** Each alien species dynamically exposes only the `Part` slots that actually resolve and render cleanly on its head mesh/UVs (e.g., skin/color variants, compatible eye/complexion/scar overlays, horn/head alternates via `Row::HeadVariant`; hiding `Hair` or `FacialHair` where incompatible).
  - **"Near-Human" Species Option:** Aggregates every option across `Part::Head`, `SkinColour`, `Complexion`, `EyeColour`, `Hair`, `FacialHair`, `Cybernetics`, `FacePaint`, and `Scars` that renders cleanly on the base human head topology/UVs (e.g., Chiss blue skin + Mirialan tattoos + Zabrak horns/scars + Sith eyes), while explicitly setting `is_alien = true` for dialogue/condition checks.
- **Tier 3 — Cutscene-Safe Adjustable Body Morphing (STO-Style):**
  - Continuous sliders layered on top of the 8 base SWTOR `BodyType`s (`bma/bmb/bmn/bmf`, `bfa/bfb/bfn/bff`):
    - **Height** (overall rig scale, tightly clamped)
    - **Build / Proportions:** Shoulder width, chest/torso depth & width, waist taper, hip/pelvis width, arm thickness/length, leg thickness/length, neck length, head scale.
  - **Cutscene-safety clamps** (see Section 3) so stage cameras, `Set Look At` eye lines, weapon grips, and FaceFX lip-sync remain intact.

---

## 2. Attachment Points in Existing Code

### A. Species & Part Filtering (`crates/swtor_world/src/creator.rs`)
- **Relaxing species locks (Tier 1):**
  - Replace the static `SPECIES: [Species; 12]` (`creator.rs:92-153`) with a richer `SpeciesDef` carrying explicit capability flags:
    - `head_uv_family: HeadUvFamily` (`HumanBase`, `Twilek`, `Togruta`, `Nautolan`, `Cathar`, `AlienUnique(&'static str)`)
    - `supports_hair: bool`, `supports_beards: bool`, `supports_cybernetics: bool`, `supports_human_complexions: bool`
    - `dialogue_alien: bool`
  - In `Catalog::options(part, body, species)` (`creator.rs:778-840`), when Tier >= 1 is active:
    - For `Part::FacialHair`: if `species.supports_hair` (or `supports_beards`), include all body-fitting `!is_cybernetic` facial hair assets rather than only assets tagged with that exact species name.
    - For `Part::Cybernetics`: if `species.supports_cybernetics`, include all body-fitting `is_cybernetic` assets.
    - For `Part::Complexion` / `Part::FacePaint` / `Part::Scars`: if `species.head_uv_family == HeadUvFamily::HumanBase`, allow shared human eyebrow/complexion layers alongside species-native ones.
- **Alien species discovery & Near-Human (Tier 2):**
  - Group `is_alien_head(&a.name)` entries (`creator.rs:810-811`) by canonical species stem (e.g. `devaronian`, `rodian`, `keldor`, `weequay`, `nikto`, `voss`, etc.), cross-referenced against `species_table()` (`chrSpeciesScalePrototype`, `creator.rs:157-166`) for display names and default scale multipliers.
  - Probe each alien species' head `.mat`/`.gr2` slot compatibility once (checking whether it supports skin-tint palettes, eye slots, or head variants) so the creator only offers working rows.
  - Add `SpeciesDef` for **Near-Human** (`head_uv_family: HumanBase`, `dialogue_alien: true`), pooling all `HumanBase`-compatible assets across playable species.

### B. Dialogue & Condition Flagging (`crates/swtor_combat_data/src/conditions.rs`, `crates/fmt_swtor/src/cnv.rs`, `character.look`)
- Extend `character.look` with:
  - `species_id` / `dialogue_alien: bool` (so **Near-Human** and Tier 2 alien species evaluate as alien in `cnd.*` condition trees and conversation branches).
  - `morphs: BodyMorphs` (optional Tier 3 slider values, defaulting to `0.0` / neutral).

### C. Skeleton Morphing & Cloth Scaling (`crates/viewer_bodies/src/lib.rs`, `crates/viewer/src/model.rs`, `crates/physics/src/cloth.rs`)
- **Bone-scale morph pass (Tier 3):**
  - Apply `BodyMorphs` as a deterministic post-pose, pre-skinning pass on the evaluated skeleton (scaling bone local matrices along canonical bone groups: spine/chest, clavicle/upper-arm/forearm, pelvis/thigh/calf, neck/head).
  - **Counter-scale attachment sockets:** Propagate non-uniform bone scales *only* to deforming skin matrices, while resetting hand/weapon/holster attachment sockets (`r_hand`, `l_hand`, `weapon_*`) to uniform scale so lightsabers, blasters, and props never skew into ellipses.
  - **Preserve `fc_*` FaceFX bones:** Apply only uniform `head_scale` at the head root so FaceFX lip-sync and eye tracking remain undistorted.
  - **Scale cloth collision capsules:** Multiply the body capsules fed into `physics::cloth::Sim` proportionally by the torso/hip/leg morph factors so skirts and capes do not clip through wider builds.

---

## 3. Cutscene & Rendering Safety Clamps (Tier 3)

To prevent breaking SWTOR's fixed stage cameras and paired animations:
1. **Height clamp:** Restrict overall height morph to **`±6%`** (or clamp within the existing `BodyType` min/max envelope `bfa`–`bmf`), avoiding floor sink or ceiling clipping.
2. **Cutscene eye-line compensation (`crates/swtor_story/src/cutscene.rs`):** Offset `CAM` mark vertical targets and `Set Look At` eye positions by the character's actual head-joint delta (`head_world_y - base_body_head_y`) so close-ups stay centered on the face.
3. **Proportion clamps:** Cap individual limb/torso girth and length sliders to **`±12–15%`** (`0.85..=1.15` scale range) so hands still meet weapon two-handed grips, belts/holsters don't float, and paired cutscene interactions stay aligned.
4. **Alien head sanity checks (Tier 2):** Automatically hide `Part::Head` helmet meshes or flag `hide_head = true` for large non-humanoid alien heads (e.g., Kel Dor, Gran, Mon Calamari) where standard helmets would clip.

---

## 4. Interaction with the Optimization Pass (`docs/OPTIMIZATION-AUDIT.md`)

- **`OPT-17` (`crates/swtor_world/src/creator.rs` — HIGH):** `Catalog::read` currently parses `head/index.xml` twice and `Creator::lines()` calls `options()` twice per part (20 filter+sort+alloc passes per UI redraw). With Tier 1/2 expanding option lists across all species and alien heads, caching `options()` per `(part, body, species, tier)` is essential before expanding the catalog.
- **`RW-06` (`AppearanceCache` & Streaming XML — HIGH):** Switching between dozens of alien species, hair/beard combos, and skin/complexion layers will stall without `AppearanceCache` caching parsed `index.xml` and color tables once per process.
- **`RW-07` (`CompiledSkeleton` & Zero-Alloc Posing — HIGH for Tier 3):** Body morphing runs every frame on posed characters. Precomputing bone-group indices (`spine_bones`, `arm_bones`, `leg_bones`, `socket_bones`) inside `CompiledSkeleton` makes the Tier 3 morph pass a fast, zero-allocation flat loop over integer bone indices (instead of string matching bone names every frame).
- **`RW-01` (sRGB LUTs & GPU-Compressed DDS — MEDIUM):** Tier 1/2 combinations (e.g., new eyebrow/complexion/scar overlays on Zabraks, Near-Humans, and alien heads) benefit directly from the row-parallel `painted_face` / 256-entry sRGB LUTs already landed in `b29029d` + `a9016af`, and will drop VRAM further once `RW-01` lands.
- **`OPT-33` (Cloth Physics — LOW-MEDIUM):** Updating cloth capsule radii from `BodyMorphs` should happen once on character dress/morph change (not recomputed every physics substep).

---

## 5. Suggested Rollout Order

1. **Tier 1 + `OPT-17` (lowest risk, pure Rust + synthetic tests):** Add `SpeciesDef` capability flags, cache `Catalog::options()`, and unlock cross-species beards, cybernetics, and human-UV eyebrows/complexions.
2. **Tier 2 (after `RW-06` `AppearanceCache`):** Auto-group alien heads into distinct species (starting with Devaronian, Rodian, Weequay, Nikto, Kel Dor, Voss), add **Near-Human** aggregate + `dialogue_alien` persistence, and auto-filter unsupported parts per alien species.
3. **Tier 3 (after `RW-07` `CompiledSkeleton`):** Add `BodyMorphs` bone-group scaling with socket counter-scaling, cloth capsule scaling, cutscene eye-line offset, and strict safety clamps.
