# Lightsaber slash marks and blaster marks

This note describes the marks that SWTOR draws on a character who is hit, and what OpenHero draws today.
It was written on 29 December 2026 from the game's own effect files and ability scripts.

**Nobody has compared these findings with the running game.**
The change to the lightsaber marks in [Proposed change](#proposed-change) is still open, and no code has been written for it.
On 30 December 2026 OpenHero got marks of its own for blaster hits ([OpenHero's blaster marks](#openheros-blaster-marks)).

Each finding below has one of three labels.

- **Checked** means that it was read in the game's files or in OpenHero's code a second time.
- **Reported** means that it comes from one research pass and was not read a second time.
- **Inferred** means that the files do not say it.

## Summary

- SWTOR draws slash marks on the body of a character who is hit by a lightsaber. It paints a picture of a glowing gash onto the chest.
- A basic lightsaber strike leaves this mark only on a critical hit. Some abilities have marks of their own.
- An ordinary blaster hit leaves no mark. It shows sparks and a flash, and plays a sound.
- OpenHero draws cuts of its own in place of SWTOR's marks. SWTOR's marks most likely never appear.
- OpenHero also draws a burn of its own where a blaster bolt hits a body.

## When SWTOR draws a mark

The ability's appearance script starts the mark when the attack animation reaches its hit and the result matches.
This table shows the basic Jedi Knight attack `epp.flurry.melee.jedi_knight.tripleblow`. Its effect names are checked. The results are reported.

| Result of the attack | Effect | Mark on the body |
|---|---|---|
| Hit | `all_saber_attack_hit_01`, with a flash and sparks | No |
| Critical hit | `all_saber_attack_crit_01` and `abilities/all/all_saber_crit_slash_01` | Yes |
| Glance | `all_saber_attack_parry_01` | No |
| Parry or deflect | `all_saber_attack_clash_01` | No |
| Miss or dodge | None of these | No |

- **Checked:** 127 script steps in 90 appearance scripts use `all_saber_crit_slash_01`. They include the basic attacks of the Jedi Knight, Jedi Consular, Sith Warrior and Sith Inquisitor, the melee attacks of NPCs, Guardian Slash, Crushing Blow, Sweeping Slash, Cauterize and Twin Arcs.
- **Reported:** Slash has sparks and flashes but no mark.
- **Reported:** Zealous Strike plays its own mark, `jk_momentumblow_impact`, with the hit.
- **Reported:** A critical hit that kills still leaves the mark. No rule was found for death, for leaving combat or for stealth.
- **Inferred:** A shielded attack behaves like a normal or a critical hit.

## The critical hit mark

All values in this table are checked in `all_saber_crit_slash_01.fxspec`. One unit in an effect file is 10 m.

| Property | Value |
|---|---|
| Kind | A flat projector that paints only the target |
| Texture | `art/fx/texture/weapon_melee/saber_scorch_01.dds` |
| Place | The bone `vfx_aim01` on the chest, moved by 7 cm |
| Size of the box | 0.15 m wide, 0.9 m long and 0.35 m deep |
| Growth | The width grows to 1.35 times over 2 seconds |
| Start | 0.033 seconds after the effect starts |
| Life | 2 seconds |
| Falloff | From 20 to 60 degrees |
| Blend | Alpha blend |

The colour runs through these values and does not depend on the blade's colour.

| Share of the 2 seconds | Red, green, blue | Opacity |
|---|---|---|
| 0% | 0.786, 0.701, 0.555 (pale) | 100% |
| 9.1% | 0.838, 0.442, 0.262 (orange) | 100% |
| 62.2% | 0.735, 0.430, 0.265 (orange) | 100% |
| 82.6% | 0.225, 0.107, 0.106 (dark red) | 100% |
| 100% | 0.218, 0.102, 0.102 (dark red) | 0% |

**The angle does not follow the blade.**

- **Checked:** The script passes `ATTACKSIDE` as `ODD` or `EVEN`, and the effect starts one of two groups that match it. Each group has its own helper particle, which the projector is attached to.
- **Reported:** The helper for `ODD` rolls by a random 0 to 40 degrees. The helper for `EVEN` rolls by 0 to 40 degrees the other way.
- **Inferred:** The projector takes that roll from its helper.
- **Inferred:** The mark follows the chest bone. It is projected again every frame, so it may slide a little on the skin.
- **Inferred:** The mark does not turn toward the attacker. The direction in which the bone faces has not been checked.

**Every target gets the same mark.** The effect file has no condition on the kind of target, so flesh, armour, droids and beasts look alike. This is checked.

## Blasters

- **Reported:** An ordinary shot shows sparks, a flash and a sound, and none of its hit effects has a projector.
- **Reported:** Of the Smuggler, Agent and Trooper shot effects that were looked at, only Leg Shot leaves a mark. The Bounty Hunter's shots were not named in that check.
- **Checked:** Leg Shot's mark uses `art/fx/texture/damage/fx_impact_mark_01.dds` and lasts 2 seconds. Its box is 2 by 2 by 3 m, so its look on the screen is uncertain.
- **Reported:** The general effect for a shot that hits the surroundings leaves no mark on a wall.

A blaster burn on an ordinary hit is therefore OpenHero's own invention. Issue 151 asked for scorch marks from blaster shots as an addon, and [OpenHero's blaster marks](#openheros-blaster-marks) are the answer to it.

## Walls and floors

- **Reported:** Only particular scripted effects mark walls and floors. Examples are the walkers on Ilum, the explosions of turrets and some attacks of bosses.
- **Not found:** No effect was found for a lightsaber that touches a wall. The effect files of the blades themselves were not found, so this is not certain.

## Effects that paint a mark on a character

A search of the effects that appearance scripts use found 48 files whose texture name fits a mark.
The textures and times below were read from the effect files again.
"Repeats" means that the colour runs in a loop. "Steady" means that the colour does not change, so the mark probably lasts as long as the effect.

| Effect | Texture | Colour time |
|---|---|---|
| `all_saber_crit_slash_01` | `saber_scorch_01` | 2 s |
| `all_overheated` | `saber_scorch_01` | repeats every 3 s |
| `jk_momentumblow_impact` | `saber_scorch_01` | 2 s |
| `jk_cauterize_impact` | `saber_scorch_01` | 5 s |
| `jk_lance_hit_01` | `saber_scorch_01` | 5 s |
| `jk_spinningslash_impact` | `saber_scorch_01` | 5 s |
| `jk_censuring_slice_projectile_hit_01` | `saber_scorch_01` | 15 s |
| `jk_zen_watchman_sentinel_aoe_impact` | `bw_blood_replacement_01` | 1.5 s |
| `jc_run_through_hit` | `bw_fx_proj_melted_hole` | 3 s |
| `jc_hemorrhage_debuff` | `impact_scorch_01` | steady |
| `sw_execute_01` | `saber_scorch_01` | 2.5 s |
| `sw_vampiric_slash_heal` | `saber_scorch_01` | 2 s |
| `sw_gore_hit_01` | `saber_scorch_01` | 5 s |
| `sw_hew_projectile_hit_01` | `saber_scorch_01` | 15 s |
| `sw_rupture_hit_01` | `saber_scorch_01` | 15 s |
| `sw_draining_presence_debuff` | `saber_scorch_01` | 1.3 s |
| `sw_tramatic_slash_debuff` | `saber_scorch_01` | steady |
| `sw_impale_impact_projectors` | `bw_fx_proj_melted_hole` | 3 s |
| `sw_berserk_annhilation_maurader_aoe_impact` | `bw_blood_replacement_01` | 1.5 s |
| `sw_bloody_slashes` | `bw_blood_replacement_01` | steady |
| `sw_force_gash_bleed` | `bw_blood_replacement_01` | repeats every 4 s |
| `si_hiddenstrike_strike_01` | `saber_scorch_01` | 3 s |
| `si_hiddenstrike_debuff_01` | `impact_scorch_01` | steady |
| `si_maul_01` | `impact_scorch_01` | steady |
| `bh_retractable_blade_target` | `saber_scorch_01` | 3 s |
| `sm_leg_shot_impact` | `fx_impact_mark_01` | 2 s |
| `sm_scoundrel_scrapper_knifedmg` | `fx_gun_damage_buff_slashes` | 0.75 s |
| `sp_backstab_01` | `saber_scorch_01` | 3 s |
| `sp_debilitate_01` | `impact_scorch_01` | 3 s |
| `sp_lethalthrow_01` | `saber_scorch_01` | 3 s |
| `sp_shiv_01` | `saber_scorch_01` | 3 s |
| `sp_operative_concealment_knifedmg` | `fx_knifedamage_buff_slashes` | 0.75 s |
| `fx_op_rishi_double_debuff_debuff` | `saber_scorch_01` | 2 s |
| `jedi_tank_droid_sleep_dart_debuff` | `saber_scorch_01` | steady |
| `trama_debuff` | `saber_scorch_01` | steady |
| `fx_deepening_wounds_debuff` | `saber_scorch_01` | steady |
| `fx_pvp_turret_impact_large` | `bw_blastermark_small` | 5 s |
| `droid_boss_impale_projector` | `bw_fx_proj_melted_hole` | 6 s |
| `valss_shoto_throw_impact` | `bw_fx_proj_melted_hole` | steady |
| `electrostaff_impale_target_loop` | `bw_fx_proj_melted_hole` | steady |
| `saber_throw_impale_target_loop` | `bw_fx_proj_melted_hole` | steady |
| `player_stab_damage` | `bw_fx_proj_melted_hole` | repeats every 3 s |

These six files are on the list too, but the second reading did not confirm their mark texture and time. Read them again before using them.

- `sw_impale_impact_01`
- `sw_shatter_dot`
- `sm_shrap_bomb_dot`
- `pvp_ilum_walker_burnmarks`
- `pvp_ilum_tall_walker_burnmarks`
- `mtx_emo_pocket_sarlacc_spit_out`

## What OpenHero draws today

OpenHero has two lightsaber effects of its own, which were adapted from KJK. The Lightsaber Marks option on the Lightsabers & Blasters page of the Addons tab turns both off. It is on by default.

| | SWTOR's critical hit mark | OpenHero's cuts on characters |
|---|---|---|
| When | Critical hits | Every hit, and every body that the blade passes through |
| Shape | One picture of a gash | The path of the blade over the skin |
| Angle | Random, up to 40 degrees to one side | The angle of the blade |
| Life | 2 seconds | 10 seconds, with a glow for the first 3 |
| Limit | None found | 8 on one body and 96 in total |

The second effect burns marks into walls and floors, which also last 10 seconds.

A cut never shows on a bare face, except from the blow that kills the character.
The rule is the same as for blaster marks ([Bare faces](#bare-faces)). A blade
that only passes through a body never cuts a bare face.

Both are heard. A blade that burns a surface plays SWTOR's sound of two blades that clash, quietly and at most every 0.1 seconds.
A blade that meets a body plays the lightsaber hit sound of the ability's own effects. When those play none within 0.1 seconds of the hit, or when the blade only passes through the body, OpenHero plays SWTOR's critical impact sound, more quietly (`crates/viewer_fx/src/saber_hits.rs`).
A hit is heard with the Lightsaber Marks option off too.

OpenHero cannot draw SWTOR's own marks correctly. This comes from reading `crates/viewer_fx/src/fx/projectors_lights.rs`, and nothing was run to confirm it.

- **A projector that paints only the target**, such as the critical hit mark, is treated as a projector on the area. It is set to paint neither objects nor terrain, so it finds no surface and draws nothing.
- **A projector that paints characters and is attached to the target**, such as those of Rupture, Hew, Gore and Execute, is drawn over every piece of the body with the body's own texture coordinates. The gash is therefore smeared over the whole body.
- **A projector that paints characters and is attached to a helper particle**, such as those of Zealous Strike and Leg Shot, looks for a body and finds the helper. It draws nothing.

## OpenHero's blaster marks

A blaster bolt that hits a character leaves a small burn on the body. A bolt that ends at a wall, the floor or an object leaves the same burn there. The Blaster Marks option on the Lightsabers & Blasters page of the Addons tab turns this off. It is on by default, and it does not depend on the Lightsaber Marks option.
The code for bodies is in `crates/viewer_fx/src/blaster_marks.rs`, and the code for surfaces is in `crates/viewer_fx/src/surface_marks.rs`. It has not been compared with anything in SWTOR, because SWTOR has no such mark. Nobody has looked at it in the running game yet.

### Which bolts leave a mark

- A normal hit, a critical hit and a glancing hit leave a mark.
- A hit that a shield generator weakens counts as a glancing hit, because its bolt still reaches the body. It leaves a mark.
- A hit whose damage an absorbing shield takes up leaves a mark too. The fight reports it as an ordinary hit.
- A bolt that misses leaves no mark, and neither does one that the target blocks, parries, deflects, dodges or resists.
- A bolt that a wall stops leaves no mark on the target.
- Damage over time leaves no mark.
- A dead body still takes marks, but not on a bare face.
- A bare face takes no mark, except from the shot that kills ([Bare faces](#bare-faces)).
- Some gun shots count as tech attacks in SWTOR, such as Snipe and Charged Burst. They leave a mark too. OpenHero knows them by their damage, which changes the weapon's damage by a share. The damage of a grenade, a dart or a missile does not.

### Marks on walls, floors and objects

- Every shot of a gun that ends at a surface leaves one mark. That includes a bolt that misses its target and a shot without a target.
- Grenades and Force powers leave no mark, because they do not fire the gun.
- The mark is cut out of the triangles that are drawn there, as a lightsaber's burn is. It does not hang past an edge, and it goes when its object goes.
- Things without collision, such as some fences and small decorations, take no mark, because bolts fly through them.
- Walls, floors and objects together hold at most 64 marks. A shot that ends more than 40 m from the camera leaves none.
- All these marks together are two draws.

### Look

| Property | Value |
|---|---|
| Size | The whole mark is 7, 10 or 16 cm wide ([Sizes](#sizes)), and the ring is about half as wide. Each mark is up to 10% larger or smaller. |
| Shape | A charred hole, an uneven molten ring, soft soot and a few short streaks. There are three variants, and each mark is turned by its own angle. |
| Colour of the glow | Hot orange for every colour of bolt. It cools through the same colours as a lightsaber cut. |
| Glow | 3 seconds |
| Life | 10 seconds. The burn fades over the last 2. |
| Place | The skin that the bolt met, 4 mm out of it. The mark is held by the body's own joints and bends with the body. |

A bolt that hits close to an older mark heats that mark again and makes no new one. The distance is 2.1 cm for a small mark, 3 cm for a medium one and 4.8 cm for a large one. A bolt that burns a larger mark than the old one makes its own.
The mark sits on the corner of the body's mesh that is nearest to the bolt's line. It can therefore be up to 6 cm beside the line, or farther when the bolt passes beside the body.

### Sizes

| Size | Width | Shots |
|---|---|---|
| Small | 7 cm | A blaster pistol, and each shot of two pistols |
| Medium | 10 cm | A rifle, a sniper rifle, the rapid shots of an assault cannon, and a shooter whose gun is not known |
| Large | 16 cm | The other shots of an assault cannon, and the heavy shots of every gun |

- A heavy shot is an attack with a cast time, such as Snipe, Aimed Shot and Charged Burst. An instant attack with a single blow is one too when its damage coefficient is at least 1.6, such as High Impact Bolt. A whole basic attack has a coefficient of 1.0.
- A fully charged heavy attack of the player is a heavy shot.
- Rapid shots are channels, such as Full Auto, and bursts of several blows, such as Hammer Shot.
- The body data gives a sniper rifle the same type as a rifle, so the two share a size.

### Bare faces

- A mark never shows on a bare face. The head, the hair and the ears belong to the face, and the neck does not. A mark beside the face stops at its edge.
- A closed helmet and a mask that covers the face take marks, and so does a droid's head.
- The head of a creature counts as a bare face. This is OpenHero's choice, because the game's data does not mark a creature's face.
- The blow that kills a character can mark its face. When a burst kills, that is the bolt that brings the killing blow. When the bolts do not say which blow they bring, it is the last bolt that lands.
- Damage over time and a blocked blow can kill too, and they leave no mark on the face.
- **Limit:** A droid that is built on a human body type, such as a skytrooper, cannot be told from a person. Its head takes no marks.
- **Limit:** A few helmets take the place of the head in the game's data, such as that of a Pyke. They count as a bare face.

### Sound

- A bolt that hits a person or a creature plays SWTOR's blaster impact on flesh.
- A bolt that hits a droid, a wall, the floor or an object plays a hard impact. The sound package of each character in the game's data says whether it is flesh or metal.
- SWTOR's blaster impact names a metal version, but the game's files hold no recording of it. OpenHero plays SWTOR's sound of a small turret laser impact in its place. This is OpenHero's choice.
- **Limit:** A few pet droids count as flesh in the game's data.

### Cost

- One body holds at most 12 marks, and all bodies together hold at most 64. The oldest mark goes first. The lightsaber cuts have limits of their own.
- A mark takes two draws while it glows and one draw after that.
- All marks share six small textures and at most 147 materials. A mark that cools changes to the next shared material, so nothing is painted for it.
- One frame makes at most 4 new marks. A hit more than 25 m from the camera makes none.
- The place of a hit is searched for once per bolt. The Blaster Hit Jolts option uses the same search.
- A mark has no light and no particles.

### Possible later addition

The marks have no smoke. A thin, pale wisp that rises from a fresh mark for a few seconds could be added later.

## Proposed change

This is a proposal. None of it is decided or written.

1. Projectors that paint the target, the caster or characters should paint the skinned meshes of the body, cut to the projector's box. The box has to follow its bone or helper every frame.
2. The shell over the whole body should stay only for projectors with the `UVSPACE` shape.
3. SWTOR's own marks should be the default, because OpenHero shows the original first. OpenHero's cuts should become an option that is off by default, so that the two do not overlap.
4. The marks on walls and floors can stay as an OpenHero extra.
5. This point said that ordinary blaster hits should leave no mark in the default game. It was decided otherwise on 30 December 2026, and OpenHero's blaster marks are on by default.

**Still to check**

- A critical hit with a basic lightsaber attack in the real game, for the look and the direction of the mark.
- Whether `ATTACKSIDE` reaches the start conditions of the effect in OpenHero.
- These effects in the running engine: `all_saber_crit_slash_01` with `ODD` and with `EVEN`, `jk_cauterize_impact`, `sw_rupture_hit_01`, `sw_impale_impact_projectors` and `sm_leg_shot_impact`.
- Effect files that no appearance script uses. They were not searched. About 100 names that scripts use were not found in the archives.
