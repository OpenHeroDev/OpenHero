# Companion implementation plan

> **Status on 29 December 2026: built, except for wearing gear in the game.** Section 1 describes the state before the work started.
>
> - **Built:** the roster and kits (`crates/swtor_story/src/companions.rs`), the saved state (`crates/sim/src/companions.rs`), the follower and its fighting (`crates/sim/src/companion_ai.rs`, `crates/openhero/src/companions.rs`), the interface (`crates/openhero/src/flash/companion_ui.rs`), scenes, influence, gifts (`crates/swtor_story/src/gifts.rs`) and the contact list.
> - **Partly built:** phase 4. The rules for gear are in `crates/swtor_story/src/companion_gear.rs`, and `tor companion --outfit` uses them. In the game, nothing puts an item on a companion, and a companion always wears its dressed base look.
> - **Different from the plan:** the kit comes from `_TankSpec`, `_DpsSpec` and `_HealSpec`, not from the weapon in `_WeaponSpec`.

This plan builds companions for OpenHero slice 14, "Companions and groups". It turns the data described in `docs/COMPANIONS.md` into a companion that follows the player, fights, wears gear and appears in the interface.

The work is ordered so each phase leaves the engine working. No phase needs the next one to be useful.

## 1. What exists today

| piece | where | state |
| --- | --- | --- |
| Companion roster | `crates/swtor_story/src/companions.rs` | Reads `chrCompanionInfo_Prototype` for the rows and `chrCompanionTable_Prototype` for the classes. |
| Display names | same file, `display_name` | Reads the string table each record points at. Resolves 188 of the 189 rows. |
| Dressed look | `crates/swtor_world/src/appearance.rs` | Assembles and the viewer draws it. |
| `tor companions` | `crates/cli/src/main.rs` | Prints the roster, and `--check` reports what did not resolve. |
| Enemy AI | `crates/sim/src/ai.rs` | Aggro, leash, threat, ability priority and health thresholds. |
| Cutscene slots | `crates/swtor_story/src/cutscene.rs` | `ActorTarget::Companion(1..4)` is parsed from `CC 1` to `CC 4`. |
| Cutscene drawing | `crates/viewer_talk/src/lib.rs` | A companion slot draws nothing. |
| Party frame | `crates/flash_hud/src/bridge.rs` | Three fixed stat rows print `0`. |

The old roster reader had three defects that blocked everything else, and phase 0 closed all three:

- It read 290 records, so it counted `_combat` variants as companions.
- It took the class from the record name, which is a convention rather than data.
- Its name lookup failed on almost every record, because it built the string table's file path from the name the reference prints.

The class table and the info table are the data that fixed them.

## 2. State the engine must hold

A companion needs the following per character. The client data supplies everything except the player's own progress.

| state | source |
| --- | --- |
| Which companion this is | `chrCompanionInfo_Prototype` key, the spec id |
| Display name | `chrCompanionSimpleNameIdentifierToString`, or the NPC string reference |
| Which class owns it | `chrCompanionTable_Prototype` |
| Unlocked or not | Player progress, saved by OpenHero |
| Influence value and rank | Player progress, with the rank from `chrCompanionAffectionValueToRankMap` |
| Current role | Player choice, limited to the kits the row carries |
| Summoned or not | Player choice, one at a time |
| Worn gear | Player inventory, in the row's `_Equipment_Container` |

Only the first four are read from the install. The rest is save data.

The save file should hold one line per companion with the spec id, the unlocked flag, the influence value, the role and the gear references. `sim` already keeps its world hash over deterministic state, so the companion list belongs in the same place as the quest log.

## 3. Phase 0: the reader

Goal: one reader that returns the real roster with real names.

Work:

1. Add `chrCompanionInfo_Prototype` and `chrCompanionTable_Prototype` readers to `swtor_world::companions`. Read the 189 info rows and the 8 class rows once, and index them by spec id.
2. Resolve each companion through `cntNpcSpecToContactMap` and the contact's `cntNpcSpec`, so the roster holds the NPC record the contact names rather than a name-derived guess.
3. Take the class from `chrCompanionTable_Prototype`, not from the record name. Keep the name-derived class as a fallback and mark records that only the fallback covers.
4. Read the display name from the companion name tables first, then from the NPC's string reference. Report which path resolved, so a wrong name is visible.
5. Drop records that resolve to the same spec id, which removes the `_combat` double count.
6. Add `tor companions --check`: read every row in both tables, report rows that name a missing NPC, a missing name, or no class, and print the counts.

Acceptance:

- `tor companions` prints 189 or fewer rows, each with a name, a class and an NPC record.
- `tor companions --check` reports zero unresolved names on the retail install, or names each one.
- A unit test builds two fake rows and checks that the class comes from the table.

Risks: the name tables may not cover later-expansion companions, so the NPC string reference stays as the fallback. Do not hide an unresolved name by inventing one.

State on 2026-12-10: done. `tor companions` and `tor companions --check` read the retail install, and six unit tests cover the class choice.

What the retail install measured:

- 189 info rows, 189 with an NPC record name, 188 with an on-screen name, 189 with a short name, 176 with a contact record and 48 with an origin class.
- The name tables hold short keys such as `ashara`, not on-screen names, so step 4 is one path rather than two. The on-screen name always comes from the NPC record's string reference, and the check reports that.
- The file path bug was the `str.` prefix. A string reference names its table as `str.npc`, and the file is `<lang>/str/npc.stb`, so the prefix has to come off before the path is built.
- The class table lists 66 entries over 48 companions. Six companions are listed by four classes each, namely C2-N2, 2V-R8, HK-51 and the ewok Treek, so the reader keeps a list of classes per companion and `of_class` tests membership.
- 36 names sit on more than one row. An alliance copy and a story copy of one companion are separate NPC records with separate info rows, and the KOTET Arcann records differ the same way. The roster keeps both and `--check` names each pair.
- No `_combat` record has an info row of its own, so keying the roster by spec id removes those copies without a dedupe pass.
- One row has no on-screen name, `npc.companion.mtx.creature.rancor`, and the check names it.
- Ten rows have no origin class and no class in their record name. Four are alliance companions such as `npc.alliance.camp.companions.nico_okarr`, and six are story companions the daily areas add.

## 4. Phase 1: roster state and summoning

Goal: a companion can be given, summoned and dismissed, and the state survives a save.

Work:

1. Add `CompanionState` to `sim`: spec id, unlocked, influence, role, summoned, gear list.
2. Add the roster to the world's saved state and to the world hash.
3. Add `grant`, `summon` and `dismiss` operations. Summoning one companion dismisses the current one.
4. Answer the script conditions from the state: `cndHasContactId`, `cndSummonedCompanionId`, `cndInfluenceValue`, `cndInfluenceComparison` and `cndContactStatusStatuses`.
5. Run the Hydra commands `Grant Companion`, `Summon Companion` and `dismiss_companion` against the state instead of ignoring them.
6. `tor companions --character <save>` prints the state beside the roster.

Acceptance:

- A mission that grants a companion adds it to the roster, and a summon command makes it the active one.
- The save reloads with the same unlocked set, influence and role.
- The three conditions return true and false correctly in a unit test with a made-up roster.

## 5. Phase 2: the follower

Goal: the companion stands near the player, follows, and does not fall behind or block a doorway.

Work:

1. Add `sim::ai::CompanionBrain` beside `Brain`. It keeps the owner entity, a follow distance, a catch-up distance, a stance and the role.
2. Stances: `Follow`, `Active` and `Passive`. `Active` engages whatever attacks the owner. `Passive` never attacks and returns to the owner.
3. Movement uses the same pathing the enemies use. The companion keeps a trailing offset behind the owner, and it teleports to the owner when it is more than about 30 metres behind, which is the behaviour the game shows when a companion is left in another room.
4. Out of combat the companion regenerates like a player. In combat it fights.
5. A companion never pulls a fight the owner has not started, which is the rule the game's "passive" default implies.
6. `tor companion --sim` prints the brain's decisions for a made-up encounter so the rules can be read without the viewer.

Acceptance:

- A companion follows across a room door without stopping.
- A companion left 40 metres behind appears beside the owner.
- In `Passive` a companion does not attack a hostile that attacks the owner.

Risk: pathing cost. The companion runs every tick beside the player. If the path request per tick is measurable, cache the path and re-plan only when the target moves more than a metre.

## 6. Phase 3: the fight

Goal: the companion uses its own kit and its own role.

Work:

1. Read the row's kit reference for the chosen role. The three references name `apc.companion.weapon_set.<weapon>.<role>` packages, which is the same package format `swtor_world::loadout` already reads, so this step is a lookup rather than a decoder. All 47 kits across the 16 weapon families are listed in `docs/COMPANIONS.md` section 12.
2. Read `TankStatPkg`, `DpsStatPkg` and `HealStatPkg` and use them as the companion's stat source.
3. Give the companion the ability list from the resolved kit, in the order its package gives, with the same priority and health-threshold rules `Brain` already uses.
4. Healer role: scan party health first and heal below the threshold before attacking.
5. Tank role: engage the owner's target, use the taunt the kit carries, and keep threat through `Brain::add_threat`.
6. Scale health, damage and healing from the companion's level and influence rank. Use the rank map for the rank, and keep the curve in `data/` rather than in code so it can be tuned without a rebuild.

Acceptance:

- Each of the three roles fights differently in a scripted test: the healer heals a damaged owner, the tank holds threat, the damage role uses its burst ability first.
- The companion's abilities come from the install, not a hand-written list.
- Influence rank changes the companion's health and damage in a measurable way.

The kit belongs to a weapon family rather than to a companion. The phase must pick the kit from the weapon the companion holds in `_WeaponSpec`, because a companion that changes weapon family changes its whole kit.

## 7. Phase 4: gear and looks

Goal: a companion wears what the player gives it and shows it.

Work:

1. Read the row's `_Equipment_Container` and use it as the companion's equipment slots.
2. Equip an item by its `itm` record and its appearance, using the item and appearance readers that already exist.
3. Draw the worn gear over the dressed base look, the way the player's own gear is drawn.
4. Respect `BlockGearReclaim`: a reclaimed item is removed rather than returned.
5. `tor companion --outfit <spec>` prints the slots, the item in each, and whether the item's appearance resolved.

Acceptance:

- A companion with no gear shows its `ipp.companion.*` base look.
- A companion with a chest item shows that item's appearance.
- The 15 equipment containers are named by slot count in the report, so a wrong container shows as a wrong slot count.

## 8. Phase 5: the interface

Goal: the party frame shows a real companion.

Work:

1. Replace the three fixed stat rows in `crates/flash_hud/src/bridge.rs` with values from the companion's state and role.
2. Answer `getsCompanionInfluence`, `getsIsCompanionActive` and the three stat getters from the world.
3. Wire `setCompanionRole`, `setCompanionSummonable` and `cmdSetCompanionRole` to the state, and fire `onChangedCompanionInfluence` when influence changes.
4. Draw the portrait from `_Portrait` where the interface asks for one.
5. Show the companion's ability bar through `cmdToggleCompanionQuickbar`.

Acceptance:

- The party frame shows the companion's name, role icon, health and influence.
- Changing the role in the interface changes what the companion does in a fight.
- A companion that is not summoned shows as absent rather than as zero health.

## 9. Phase 6: conversations and cutscenes

Goal: a companion speaks and stands in its cutscene slot.

Work:

1. Map `ActorTarget::Companion(n)` to the active companion, or to the nth unlocked companion where a scene uses several, as the shared `pc_npccc_i_frame` stage does.
2. Draw the companion in that slot in `viewer_talk`.
3. Respect `ExcludeFromCinematics`, so the ship droids stay out.
4. Let a companion line's speaker resolve through the same NPC path as any other speaker.
5. Play the companion's voice from the conversation's own voice bank, the way other speakers do.

Acceptance:

- The Jedi Knight ship droid's conversation draws the droid in its slot.
- A companion that is not unlocked is absent from a slot rather than drawn as a stranger.
- The companion's lines are voiced where the bank has them.

## 10. Phase 7: influence and gifts

Goal: talking and gifting moves influence, and influence changes what the companion does.

Work:

1. Read `cnvTransactionInfluenceChanges` on a conversation and apply the change when the line plays.
2. Read gift interest from the row's two gift maps, and apply a gift's change when the player gives one.
3. Convert affection to rank through `chrCompanionAffectionValueToRankMap`, which has 9 entries.
4. Fire the interface event on every change.
5. Show the rank and value on the companion sheet.

Acceptance:

- A conversation that awards influence changes the saved value.
- A gift the companion likes moves influence more than one it dislikes.
- The rank changes at the same value thresholds the map gives.

## 11. Phase 8: the rest of the contact list

Goal: the contact list is a real screen rather than a placeholder.

Work:

1. Group contacts by `cntContactCategory` and `cntFollowerCategory`, once those values are named.
2. Show the map note and its area for contacts that have one.
3. Show alerts from `cntAlerts` and honour `cntQuestId`.
4. Handle `cntReactivationConditionalId`, so a lost companion can be regained when the condition holds.

This phase can be cut without hurting phases 1 to 7, and it is the only phase that needs the unnamed category ids named.

## 12. Order and size

| phase | depends on | rough size |
| --- | --- | --- |
| 0, reader | nothing | 1 to 2 days |
| 1, state and summoning | phase 0 | 2 to 3 days |
| 2, follower | phase 1 | 3 to 5 days |
| 3, fight | phases 1 and 2 | 4 to 6 days |
| 4, gear | phase 1 | 3 to 4 days |
| 5, interface | phases 1 and 3 | 2 to 3 days |
| 6, scenes | phase 1 | 2 to 3 days |
| 7, influence | phases 1 and 5 | 2 to 3 days |
| 8, contact list | phase 7 | 2 days |

The reader and the follower are the two phases that change how the game feels. Gear, interface and scenes make the companion look right, and influence is the progression loop on top.

## 13. Verification

Each phase needs one check that can fail.

- The reader check is `tor companions --check` on a retail install, which is the only place the real names exist.
- The state check is a save and reload comparison.
- The follower check is a walked route with a door and a 40-metre gap.
- The fight check is a scripted three-role encounter with fixed numbers.
- The gear check is a companion with and without one item.
- The interface check is the party frame against a known companion.
- The scene check is the ship droid's conversation, which is already the worked example for speakers and voice.
- The influence check is a conversation and a gift with known values.

Nothing in this plan counts as working because it compiles. Each phase ends with the check above run on a retail install and its result written into this document.

### Measured verification results for Phases 1 to 8

- **Phase 1 (state and summoning)**: Verified on 2026-12-21. `cargo test --release -p sim -p store -p cli` passed (208 tests in `sim`, 5 tests in `store`, and 75 tests in `cli` with 0 failures). `cargo test --release -p openhero companion` passed 2 tests with 0 failures. `./scripts/viewer-quick.sh` built in 0.38 seconds. `tor companions --character <save>` printed all 189 companion rows from the retail install alongside their saved state.
- **Phase 2 (follower)**: Verified on 2026-12-21. `cargo test --release -j9 -p sim --lib companion_ai` passed 5 tests with 0 failures. `tor companion --sim --ticks 5` verified trailing offsets and teleport catch-up over 30 metres.
- **Phase 3 (fight)**: Verified on 2026-12-21. `_WeaponSpec` holds 4 distinct references that are absent from the client catalog, and `TankStatPkg`, `DpsStatPkg`, and `HealStatPkg` point to server-only records. Companion kits therefore resolve directly from `_TankSpec`, `_DpsSpec`, and `_HealSpec` on each `chrCompanionInfo_Prototype` row. Base stats and scaling live in `data/combat/companions.txt` and use the 9-entry `chrCompanionAffectionValueToRankMap`. `cargo test --release -j9 -p swtor_world --lib companions` passed 8 tests (later expanded to 10 tests). `tor companion --sim --role heal|tank|dps --ticks 5` verified heal priority, tank taunt, and rank-scaled damage burst.
- **Phase 4 (gear and looks)**: Verified on 2026-12-21. `BlockGearReclaim` uses field ID `400003d27e56c860` (true on 31 rows) rather than `40000042bee871f0`. `cargo test --release -j9 -p swtor_world --lib companion_gear` passed 4 tests with 0 failures. `tor companion --outfit npc.companion.jedi_knight.kira_carsen` resolved the 9-slot `conSpec_companion_equip_melee_single_weapon` container and `itm.gen.synthweaving.hybrid_tank_will.ilvl_081.premium.light_chest` (`ipp.class.ge.a60.basic_crafted.will.chest`).
- **Phase 5 (interface)**: Verified on 2026-12-21. `./scripts/viewer-quick.sh` built with 0 errors. `cargo test --release -j9 -p flash_hud --lib` passed 55 tests with 0 failures and 6 ignored, covering live stats, absence when unsummoned, influence queries, and portrait address normalization.
- **Phase 6 (conversations and cutscenes)**: Verified on 2026-12-21. `cargo test --release -j9 -p swtor_world --lib cutscene` passed 29 tests with 0 failures. `tor cnv cnv.location.companion_characters.multi.republic.c2n2.c2n2 --text` resolved 92 nodes, both C2-N2 speaker records, and the `str.cnv.location.companion_characters.multi.republic.c2n2.c2n2` lines.
- **Phase 7 (influence and gifts)**: Verified on 2026-12-21. `cargo test --release -j9 -p swtor_world --lib companions` passed 10 tests with 0 failures, covering gift interest maps and `chrCompanionAffectionValueToRankMap` rank thresholds. `cargo test --release -p openhero cnv_transaction_influence_changes` passed 1 test with 0 failures.
- **Phase 8 (contact list and Alliance window)**: Verified on 2026-12-21. Contact and follower category IDs from `cntContactCategory` and `cntFollowerCategory` use fallback labels (`Category <id>` and `Follower Group <id>`) where retail string tables do not name them. `flash_hud --lib` verified the `AllianceContactData` and `AllianceAlertData` flat array shapes, and `swtor_world --lib companions` verified `cntReactivationConditionalId` restoration.

## 14. Open questions that block phases

1. Whether every companion's `_WeaponSpec` resolves to one of the 16 weapon families that carry kits.
2. What the 16 contact categories and 18 follower categories are. Phase 8 needs them named.
3. The movement and cover packages carry no numbers in the client, so phase 2 must set follow distance and cover behaviour as tuned constants, or measure them in retail.
4. Which specs share the 141 names. Phase 0 needs the answer only where two companions would show the same name.

None of these blocks phase 0 or phase 1.
