# Known gaps after the open bug fixes

This document lists what is still missing, unproven or unchecked after the fixes of 31 December 2026 for issues #23, #27, #32, #33, #68, #69, #70, #112, #229, #230, #231, #232 and #235. It also covers the lightsaber workbench, the cloth at the hips and the settings window on the main menu. The fixes pass the automated tests. Nobody had played them when this was written.

## Weapons and holsters

- **Weapons that should be invisible.** Some NPC records put an item in the main hand whose row in the weapon table has no model. OpenHero then guesses a model and shows a weapon. The off hand is already correct. The main hand was left alone, because an NPC without a weapon model may also change its stance. The records are in "NPC records with an invisible weapon" below.
- **Holsters without a file.** `rifle_sniper_adon_reward_a01_v01` and `rifle_sniper_nahut_a01_v01` name a holster file that the install does not have. The scabbard of `electroblade_mtx32_a01_v01` could not be read in one check and was found in another, so it needs a look in the game.
- **Two holsters on one bone.** `blaster_mtx48_a01_v01` and `blaster_mtx49_a01_v01` have two holster models in one effect, and OpenHero puts both on the same bone.
- **Body size.** Holsters and the boxes of painted glows do not grow with the body. A tall character may lose a little of a glow at the tip of a blade.
- **Distortion.** The second material of `rifle_mtx32` and `rifle_sniper_mtx32` uses a distortion shader. Its look is unchecked.
- **Sabers without a blade point.** `dualsaber_mtx_gothic_master_a01_v02` and `dualsaber_mtx06_a01_v02` have no point for the blade, so their effect plays once for the whole weapon.
- **Vibroswords without lightning points.** `electroblade_low03_a01` and `electrostaff_low01` lack the points that their lightning names. The lightning probably shrinks to one point.
- **Glows on weapons that are put away.** An NPC of the area that has no effect id does not show them.
- **Weapon pieces with bones.** Painted glows are not drawn on them.

## Effects

- **Helper nodes.** OpenHero removes every helper node of an effect at its stop event, even one that is marked to fade normally. SWTOR probably keeps those, so the glow of the Overcharged tuning should follow the hilt while it fades. The resolved node needs a field for how it stops.
- **Opaque models in effects.** They use only their colour texture and tint, not the full material that a weapon in the hand has. One with a fade-in stays slightly transparent after the fade.
- **Projectors on a character's helper node.** A projector that uses the texture coordinates of the mesh paints nothing there.
- **Tunings that were not audited.** These use the older path for projectors in the world: Damaged, Fire, Flamethrower, Gemini Pulse, Holoweapon, Iokath, Laser, Lightning, Large Lightning, Purple Haze Darkside, Riot Control, Sovex Lightning and Umbaran.
- **One frame at the world's origin.** Some shapes that an effect's particles start are at the origin of the world for their first frame.

## Lightsaber workbench

- The workbench has no bloom, and a blade goes out at once instead of shrinking.
- The install has no icon file for the Pure Black crystal.
- The names of the colours come from the words that most crystals of a colour share. The game has no list of them.
- `legacy_saber_colour` in `crates/looktool/src/ui_browser.rs` still has the older colour table, which is wrong. Only the look tool uses it.

## Cloth

- **Springs.** Version 4 of the cloth format has a spring value for each particle, and OpenHero does not use it. It is set only on two particles of `chest_invisible_[bt]_med_ge_a138_cape`, on all eight body types, so that cape probably sags.
- **Files that cannot be read.** Ten files use version 1 or 2 of the format and get no cloth simulation. They are `chest_capetight_[bt]_med_ge_mtx09_loin` on all eight body types, `chest_invisible_bmn_med_jk_mtx19_hoodup` and `chest_invisible_bmn_med_jk_mtx19_hooddown`.
- **Cloth that still bends sharply.** `chest_tight_[bt]_heavy_sw_tier_a03_loin` bends about 83 degrees while running on the bodies `bfn` and `bmn`. `chest_tightskin04_bmf` reaches 71 degrees. Both `robe01` bodies reach about 60 degrees. Nobody has compared these with SWTOR.
- **Cloth below the ground.** Close to the camera, a triangle that is wholly below the ground is pushed further down. Whether SWTOR does the same is unconfirmed.

## Music

- **Cues without music.** The encounters in "Encounters whose cue is silent" below name a cue that has no music in the sound bank. SWTOR is probably silent there as well.
- **Inferred rules.** A fight counts as over after 1.5 seconds. OpenHero decides for itself when a fight is won. The music of a fight waits during a conversation.
- **Track order.** Whether a cue plays its tracks in order or at random was read from the sound bank by a rule of thumb.

## Conversations and cutscenes

- **Speakers that stay unknown.** Three conversations have 23 lines whose speaker nobody can name: `doctor_dal_boral`, `convert_test` and Scorpio in `vo_holding`. No mouth moves for them, and the log names the missing speaker.
- **Speakers treated as the main character.** In up to eight conversations the only speaker without a name is taken for the character the player talks to. They are `contractor_prin`, `advanced_class.bounty_hunter`, `ramir`, `conversation_npc`, `testerfruehfinal`, `saber`, `cin_tykan` and `crate_object`. This is an inference.
- **Possible mix-up.** In `advanced_class.bounty_hunter`, Merrk Kelborn may be taken for the main character. The trainer's lines would then have no speaker. Nothing was found that starts this conversation.
- **Scenes without a main character.** A speaker without a name stays unknown when an object or a script starts the scene. This may affect `crate_object`.
- **Raw names.** A speaker who is known only from the cast list has no body of their own and is shown by the last part of the record name, such as `sergeant_trila`.
- **Close-ups that look too tight (#23).** The cause is unproven. SWTOR uses the cameras of the stage for close-ups and OpenHero uses the camera table. SWTOR's close-ups show about 35 cm of height and ours show 43 cm. Whether to follow SWTOR is undecided.

## Invisible pieces on Windows (#27)

- The cause is unproven, and no Windows machine was available for a test.
- The log does not name a piece that has no draw function, a view without render phases, a piece that is missing only from the depth pass or the shadows, or a piece that is drawn in the wrong way.
- New gear waits once on the character and once more in the character window's preview, for up to three seconds each.
- On the character select screen, the old character can stand in the place of the new one for up to three seconds.

## Interface

- **Small screens (#229).** Only windows that the player opens are larger. Action bars, chat, tooltips and character frames keep their size. An open drop-down list can be up to 17 percent smaller than its window. A window whose hidden content makes it seem larger grows less than it could.
- **Text sharpness.** Letters can still land between two pixels. A fix needs a change in Ruffle's text drawing.
- **Abandoned missions (#235).** The mission log is now saved after a mission is abandoned, and the person who gave a mission gives it again. Missions that come from a holocom call, from an object or from a scene that starts by itself cannot be taken again yet. Script overrides that stay after abandoning are another possible cause of what the player saw.
- **Action camera (#232).** With a locked target, the first press of Start or Escape unlocks the target and the second opens the menu.

## Older code that was not audited

- `stow_weapons`, `holster_weapons` and `saber_blades` in `crates/viewer_bodies/src/lib.rs`, beyond the lines that changed.
- The older projector path for characters and for the world in `crates/viewer_fx/src/fx/projectors_lights.rs`.
- The rest of the effect, cutscene and music code that these fixes do not touch.

## Encounters whose cue is silent

`action.highintensity.imperial_07` (main cue, 41 encounters):

- `enc.daily_area.iokath.world.mission_2.enc_republic_walker`
- `enc.exp.excavation.roth.multi.arcanum.enc_tagriss_intro_adds`
- `enc.exp.excavation.roth.multi.belsavis.event_2.enc_dread_guardsman_varrow`
- `enc.location.alderaan.mob.hub4.shared.poi35_organa_recon_camp.poi35_organa_recon_camp_mob01_sf01`
- `enc.location.alderaan.mob.hub4.shared.poi35_organa_recon_camp.poi35_organa_recon_camp_mob01_sf01_aggro`
- `enc.location.balmorra.mob.hub1.red2.poi01_barasin_refuse_yards.poi01_barasin_refuse_yards_boss01`
- `enc.location.balmorra.mob.hub3.green1.poi03_abandoned_terrorist_training_facility.poi03_abandoned_terrorist_training_facility_boss01_sf01`
- `enc.location.balmorra.mob.hub3.green1.poi03_abandoned_terrorist_training_facility.poi03_abandoned_terrorist_training_facility_mob01_sf02`
- `enc.location.belsavis.class.smuggler.aiding_and_abetting.officer_legat`
- `enc.location.belsavis.class.spy.heist.enc_cortess`
- `enc.location.belsavis.class.spy.heist.enc_cortess_bodyguards`
- `enc.location.belsavis.mob.hub5.poi06_special_projects_prisoner_transfer.poi06_special_projects_prisoner_transfer_staged06`
- `enc.location.dromund_kaas.mob.poi15_gratham_estate.poi15_gratham_estate_mob01_sf02`
- `enc.location.hoth.mob.hub4.poi29_pirate_vault.poi29_pirate_vault_mob01_sf01`
- `enc.location.hoth.mob.hub5.poi23_crescent_cavern.poi23_crescent_cavern_mob01_sf01`
- `enc.location.hutta.class.bounty_hunter.my_sponsorship.enc_bashrar`
- `enc.location.hutta.class.bounty_hunter.my_sponsorship.enc_ortoggan`
- `enc.location.hutta.class.bounty_hunter.my_sponsorship.enc_underboss_korkresh`
- `enc.location.hutta.mob.poi10_old_muckworks.poi10_old_muckworks_mob03_sf01`
- `enc.location.nar_shaddaa.bronze.imperial.botched_interrogation.enc_sav_darnell`
- `enc.location.nar_shaddaa.class.sith_sorcerer.inspiring_the_masses.enc_saben`
- `enc.location.nar_shaddaa.mob.hub2.green.emp1.room13.poi03_mutotech_labs.poi03_mutotech_labs_mob01_sf01`
- `enc.location.nar_shaddaa.mob.hub4.red.shared.room09.poi14_imperial_prison.poi14_imperial_prison_boss01_adds_sf01`
- `enc.location.nar_shaddaa.mob.hub4.red.shared.room09.poi14_imperial_prison.poi14_imperial_prison_mob01_sf01`
- `enc.location.open_worlds.class.sith_warrior.chapter_3.declaration_of_war.trey_yen_himself`
- `enc.location.open_worlds.class.sith_warrior.chapter_3.declaration_of_war.trey_yens_captain`
- `enc.location.open_worlds.class.sith_warrior.chapter_3.declaration_of_war.trey_yens_captain_nc`
- `enc.location.open_worlds.class.sith_warrior.chapter_3.declaration_of_war.trey_yens_forces`
- `enc.location.open_worlds.class.smuggler.chapter_3.the_butcher.chane_and_desora`
- `enc.location.open_worlds.class.smuggler.chapter_3.the_butcher.enc_chane`
- `enc.location.open_worlds.class.smuggler.chapter_3.the_butcher.enc_desora`
- `enc.location.taris_imperial.world.gaining_ground.enc_master_cerik`
- `enc.location.taris_imperial.world.gaining_ground.enc_security_droids`
- `enc.test.ammer.random_dungeon.mob.tier_1.revanites.enc_t1_boss_revanites`
- `enc.test.ammer.random_dungeon.mob.tier_1.trandoshans.enc_t1_boss_trandoshans`
- `enc.test.ammer.random_dungeon.mob.tier_2.revanites.enc_t2_boss_revanites`
- `enc.test.ammer.random_dungeon.mob.tier_2.trandoshans.enc_t2_boss_trandoshans`
- `enc.test.qa.raid_50.force.trash.trash`
- `enc.ventures.challenge_mode.korriban.challenge_boss_1`
- `enc.ventures.challenge_mode.korriban.challenge_boss_2`
- `enc.ventures.challenge_mode.korriban.challenge_boss_3`

`action.highintensity.manaan_boss` (main cue, 1 encounters):

- `enc.test.bweir.manaan_music_test`

`epicevent.action.set_itsyourdestiny` (main cue, 5 encounters):

- `enc.location.korriban.class.sith_warrior.a_new_master.overseer_tremel_fight`
- `enc.location.nar_shaddaa.class.jedi_wizard.shadowtown.enc_duras_fain`
- `enc.location.open_worlds.class.jedi_wizard.chapter_2.to_serve_the_king.enc_blaesus`
- `enc.location.taris_imperial.world.gaining_ground.enc_thana_vesh`
- `enc.qtr.1x4.raid.asation.enemy.trash.enc_secret_cave`

`epicevent.action.set_itsyourdestinybackground` (main cue, 2 encounters):

- `enc.location.open_worlds.class.sith_sorcerer.chapter_2.sith_hierarchy.enc_ergast`
- `enc.test.training.jkoch.class.stih_warrior.the_final_trial.ancient_droid`

`event.heroicmoment_05` (success cue, 11 encounters):

- `enc.event.bounty_hunting.crime_bosses.enc_coruscant_crime_boss`
- `enc.exp.01.bothawui.class.jedi_consular.broken_shield.enc_generator_boss`
- `enc.exp.01.bothawui.class.jedi_knight.blight_of_bothawui.enc_colonel_blight`
- `enc.exp.macrobinoculars.roth.imperial.dromund_kaas.enc_dro_lieutenant`
- `enc.exp.macrobinoculars.roth.multi.belsavis.shroud_event_2.enc_belsavis_lieutenant`
- `enc.exp.macrobinoculars.roth.multi.quesh.shroud_event_1.enc_quesh_lieutenant`
- `enc.location.alderaan.bronze.republic.a_spy_in_house_organa.elric_organa_hostile`
- `enc.location.alderaan.bronze.republic.missing_holocron.enc_sith_lord_tobius`
- `enc.qtr.1x2.daily.the_black_hole.imperial.scour_the_black_hole.boss_droid`
- `enc.qtr.1x2.daily.the_black_hole.republic.black_hole_reclamation.rep_boss`
- `enc.test.ammer.random_dungeon.traps.tier_1.floor_05.enc_gas_room_droids`

## NPC records with an invisible weapon

`itm.npc.invisible.saber_dual` (melee main hand, 49 records):

- `npc.event.rakghoul.alderaan.shared.infected_attacker_rare`
- `npc.event.rakghoul.corellia.shared.infected_attacker_rare`
- `npc.event.rakghoul.tatooine.shared.infected_attacker_rare`
- `npc.location.flashpoint.shared.rakghouls.multi.shared.major_byzal_infected`
- `npc.qtr.1x1.flashpoint.kaon.enemy.difficulty_1.boss.horde.infected_bomber`
- `npc.qtr.1x1.flashpoint.kaon.enemy.difficulty_1.boss.horde.infected_grappler`
- `npc.qtr.1x1.flashpoint.kaon.enemy.difficulty_1.boss.horde.infected_hunter`
- `npc.qtr.1x1.flashpoint.kaon.enemy.difficulty_1.boss.horde.infected_sleeper`
- `npc.qtr.1x1.flashpoint.kaon.enemy.difficulty_1.trash.trash_infected_bomber`
- `npc.qtr.1x1.flashpoint.kaon.enemy.difficulty_1.trash.trash_infected_grappler`
- `npc.qtr.1x1.flashpoint.kaon.enemy.difficulty_1.trash.trash_infected_hunter`
- `npc.qtr.1x1.flashpoint.kaon.enemy.difficulty_1.trash.trash_infected_hunter_boss`
- `npc.qtr.1x1.flashpoint.kaon.enemy.difficulty_1.trash.trash_infected_sleeper`
- `npc.qtr.1x1.flashpoint.kaon.enemy.difficulty_2.boss.horde.infected_bomber`
- `npc.qtr.1x1.flashpoint.kaon.enemy.difficulty_2.boss.horde.infected_grappler`
- `npc.qtr.1x1.flashpoint.kaon.enemy.difficulty_2.boss.horde.infected_hunter`
- `npc.qtr.1x1.flashpoint.kaon.enemy.difficulty_2.boss.horde.infected_sleeper`
- `npc.qtr.1x1.flashpoint.kaon.enemy.difficulty_2.trash.trash_infected_bomber`
- `npc.qtr.1x1.flashpoint.kaon.enemy.difficulty_2.trash.trash_infected_grappler`
- `npc.qtr.1x1.flashpoint.kaon.enemy.difficulty_2.trash.trash_infected_hunter`
- `npc.qtr.1x1.flashpoint.kaon.enemy.difficulty_2.trash.trash_infected_hunter_boss`
- `npc.qtr.1x1.flashpoint.kaon.enemy.difficulty_2.trash.trash_infected_sleeper`
- `npc.qtr.1x2.flashpoint.lost_island.enemy.difficulty_1.boss.lorrick.rakghoul_add_doctor_asirr`
- `npc.qtr.1x2.flashpoint.lost_island.enemy.difficulty_1.boss.lorrick.rakghoul_add_doctor_asirr_friendly`
- `npc.qtr.1x2.flashpoint.lost_island.enemy.difficulty_1.boss.lorrick.rakghoul_add_doctor_evad`
- `npc.qtr.1x2.flashpoint.lost_island.enemy.difficulty_1.boss.lorrick.rakghoul_add_doctor_evad_friendly`
- `npc.qtr.1x2.flashpoint.lost_island.enemy.difficulty_1.boss.lorrick.rakghoul_add_doctor_ingrol`
- `npc.qtr.1x2.flashpoint.lost_island.enemy.difficulty_1.boss.lorrick.rakghoul_add_doctor_ingrol_friendly`
- `npc.qtr.1x2.flashpoint.lost_island.enemy.difficulty_1.boss.lorrick.rakghoul_add_doctor_proxinus`
- `npc.qtr.1x2.flashpoint.lost_island.enemy.difficulty_1.boss.lorrick.rakghoul_add_doctor_proxinus_friendly`
- `npc.qtr.1x2.flashpoint.lost_island.enemy.difficulty_1.boss.lorrick.rakghoul_add_doctor_simlo`
- `npc.qtr.1x2.flashpoint.lost_island.enemy.difficulty_1.boss.lorrick.rakghoul_add_doctor_simlo_friendly`
- `npc.qtr.1x2.flashpoint.lost_island.enemy.difficulty_1.boss.lorrick.rakghoul_add_doctor_tarkom`
- `npc.qtr.1x2.flashpoint.lost_island.enemy.difficulty_1.boss.lorrick.rakghoul_add_doctor_tarkom_friendly`
- `npc.qtr.1x2.flashpoint.lost_island.enemy.difficulty_1.trash.icebox.rakghoul_aggressor`
- `npc.qtr.1x2.flashpoint.lost_island.enemy.difficulty_2.boss.lorrick.rakghoul_add_doctor_asirr`
- `npc.qtr.1x2.flashpoint.lost_island.enemy.difficulty_2.boss.lorrick.rakghoul_add_doctor_asirr_friendly`
- `npc.qtr.1x2.flashpoint.lost_island.enemy.difficulty_2.boss.lorrick.rakghoul_add_doctor_evad`
- `npc.qtr.1x2.flashpoint.lost_island.enemy.difficulty_2.boss.lorrick.rakghoul_add_doctor_evad_friendly`
- `npc.qtr.1x2.flashpoint.lost_island.enemy.difficulty_2.boss.lorrick.rakghoul_add_doctor_ingrol`
- `npc.qtr.1x2.flashpoint.lost_island.enemy.difficulty_2.boss.lorrick.rakghoul_add_doctor_ingrol_friendly`
- `npc.qtr.1x2.flashpoint.lost_island.enemy.difficulty_2.boss.lorrick.rakghoul_add_doctor_proxinus`
- `npc.qtr.1x2.flashpoint.lost_island.enemy.difficulty_2.boss.lorrick.rakghoul_add_doctor_proxinus_friendly`
- `npc.qtr.1x2.flashpoint.lost_island.enemy.difficulty_2.boss.lorrick.rakghoul_add_doctor_simlo`
- `npc.qtr.1x2.flashpoint.lost_island.enemy.difficulty_2.boss.lorrick.rakghoul_add_doctor_simlo_friendly`
- `npc.qtr.1x2.flashpoint.lost_island.enemy.difficulty_2.boss.lorrick.rakghoul_add_doctor_tarkom`
- `npc.qtr.1x2.flashpoint.lost_island.enemy.difficulty_2.boss.lorrick.rakghoul_add_doctor_tarkom_friendly`
- `npc.qtr.1x2.flashpoint.lost_island.enemy.difficulty_2.trash.icebox.rakghoul_aggressor`
- `npc.qtr.1x6.raid.darvannis.enemy.difficulty_1.trash.pirate_stimfiend`

`itm.npc.invisible.vibroblade` (melee main hand, 36 records):

- `npc.alliance.desperate_defiance.shared.boss.acklay_hutt_droid.acklay_hutt_droid`
- `npc.alliance.galactic_threads.ilum.survey_team_leader_zombie`
- `npc.alliance.galactic_threads.ilum.survey_team_leader_zombie_corpse`
- `npc.alliance.galactic_threads.ilum.survey_team_zombie`
- `npc.alliance.galactic_threads.ilum.survey_team_zombie_alt`
- `npc.alliance.hoth.blizz.ugnaught_leader`
- `npc.alliance.hoth.blizz.ugnaught_mechanic`
- `npc.exp.excavation.roth.multi.arcanum.rakghoul_boss.boss_1`
- `npc.exp.excavation.roth.multi.arcanum.rakghoul_boss.boss_2`
- `npc.exp.excavation.roth.multi.arcanum.rakghoul_boss.boss_3`
- `npc.exp.excavation.roth.multi.arcanum.rakghoul_boss.boss_4`
- `npc.exp.seasons.01_dailies.the_arena.group_09.weak_01`
- `npc.exp.seasons.02.ep_03.mob.skytrooper_stealth_01`
- `npc.exp.seasons.02.ep_04.trash.zakuul.skytrooper_melee`
- `npc.exp.seasons.02.ep_08.boss_group_01.stealth_01`
- `npc.exp.seasons.02.ep_08.mob.standard_bms_03`
- `npc.exp.seasons.02.ep_09.mob.standard_bms_03`
- `npc.exp.seasons.02_uprisings.station256.boss_3.za99_mine`
- `npc.exp.uprisings.rakata_prime.landing.ambush.skytrooper_stealth_melee_scout`
- `npc.exp.uprisings.rakata_prime.landing.boss_1.skytrooper_stealth_scout_melee`
- `npc.flashpoint.elom.shared.boss.bonus_boss.battledroid`
- `npc.flashpoint.manaan.shared.boss.hard.stivastin`
- `npc.flashpoint.manaan.shared.boss.stivastin`
- `npc.flashpoint.manaan.shared.stivastin_cine`
- `npc.flashpoint.star_fortress.boss.solo_boss.station_ai_droid`
- `npc.galactic_seasons.season_5.missions.mission_3.dispensed_droid`
- `npc.galactic_seasons.season_5.missions.mission_3.droid_boss`
- `npc.location.flashpoint.shared.the_streets_of_cademimu.enemy.boss_smuggler_ugnaught`
- `npc.operation.ilum_lair.boss.fleshdroid.fleshdroid`
- `npc.operation.ilum_lair.boss.fleshdroid.fleshdroid_vet`
- `npc.operation.iokath.enemy.difficulty_1.boss.aivelesne.add_initial_obelisk`
- `npc.operation.iokath.enemy.difficulty_1.boss.scyva.sterilization_array_module`
- `npc.operation.rishi.enemy.difficulty_1.boss.buddy_battledroid.astromech`
- `npc.qtr.flashpoint.rishi.flashpoint_2.mob.shared.poi03.weak_01`
- `npc.qtr.flashpoint.rishi.flashpoint_2.mob.shared.poi03.weak_01_hard`
- `npc.stronghold.test.stivastin`

`itm.npc.invisible.saber_red` (melee main hand, 15 records):

- `npc.dynamic_events.dromund_kaas.dark_temple.wretch_king_1.sith_spirit`
- `npc.exp.seasons.01.ep_15.mob.boss_01_pre_combat`
- `npc.exp.seasons.02.ep_08.story.valkorion_polymorph`
- `npc.exp.seasons.02.ep_09.story.valkorion`
- `npc.location.flashpoint.shared.the_streets_of_cademimu.enemy.hard.boss_smuggler_ugnaught`
- `npc.operation.oricon.fortress.enemy.difficulty_1.boss.mecha_rancor.ugnaught`
- `npc.qtr.1x1.flashpoint.kaon.enemy.difficulty_1.trash.trash_infected_weak`
- `npc.qtr.1x1.flashpoint.kaon.enemy.difficulty_2.trash.trash_infected_weak`
- `npc.qtr.1x2.flashpoint.lost_island.enemy.difficulty_1.boss.battledroid.boss_battledroid_friendly`
- `npc.qtr.1x2.flashpoint.lost_island.enemy.difficulty_2.boss.battledroid.boss_battledroid_friendly`
- `npc.qtr.1x2.raid.denova.enemy.difficulty_1.trash.trash_miner_ugnaut`
- `npc.qtr.1x2.raid.denova.enemy.difficulty_2.trash.trash_miner_ugnaut`
- `npc.qtr.1x2.raid.denova.enemy.difficulty_3.trash.trash_miner_ugnaut`
- `npc.qtr.1x2.raid.denova.enemy.difficulty_4.trash.trash_miner_ugnaut`
- `npc.test.ammer.hutt_boss_test`

`itm.npc.invisible.rifle_fakemelee` (melee main hand, 9 records):

- `npc.dynamic_events.dantooine.snow_biome.level_1.iceweeds.shaclaw_mob_normal_attacking`
- `npc.dynamic_events.dantooine.world_boss.battledroid`
- `npc.dynamic_events.dantooine.world_boss.meltdown.battledroid`
- `npc.dynamic_events.dantooine.world_boss.mini_boss.battledroid`
- `npc.dynamic_events.ryloth.battle_events.sky_palace.sky_palace_3.probe_add`
- `npc.operation.deepstation.difficulty_1.boss.ip_cpt.enforcers.inferno_enforcer`
- `npc.operation.deepstation.difficulty_1.boss.ip_cpt.enforcers.overload_enforcer`
- `npc.operation.iokath.enemy.difficulty_1.boss.izax.hull_cutter`
- `npc.test.aberryman.enforcer_test`

`itm.npc.invisible.saber_blue` (melee main hand, 6 records):

- `npc.exp.macrobinoculars.roth.multi.nar_shaddaa.shroud_finale.bnk_series_droid_melee`
- `npc.exp.macrobinoculars.roth.multi.nar_shaddaa.shroud_finale.bnk_series_droid_melee_bossfight`
- `npc.exp.seasons.01.ep_15.mob.boss_01`
- `npc.exp.seasons.01.ep_15.mob.boss_01_clone`
- `npc.exp.seasons.02.ep_08.boss_group_03.boss_03`
- `npc.qtr.1x6.raid.darvannis.enemy.difficulty_1.trash.shock_droid`

`itm.npc.invisible.assaultcannon_fakemelee` (melee main hand, 4 records):

- `npc.conquest.nar_shaddaa.vendor.shady_business`
- `npc.exp.excavation.roth.multi.arcanum.mob.purge_droid_standard`
- `npc.flashpoint.manaan.shared.boss.hard.sairisi_security_droid_hard`
- `npc.flashpoint.manaan.shared.boss.sairisi_security_droid`

`itm.npc.custom.rifle.short_ranged_invis_red_15m` (ranged main hand, 2 records):

- `npc.blueprints.droid.probe_droid.short_range.weak_15m`
- `npc.exp.seasons.01.ep_10.mob_group_01.strong_01_droid`

`itm.npc.custom.rifle.short_ranged_invis_red_10m` (ranged main hand, 2 records):

- `npc.blueprints.droid.probe_droid.short_range.weak_10m`
- `npc.exp.seasons.01.ep_07.mob.poi01_b.strong_01`

`itm.npc.custom.rifle.short_ranged_invis_orange_10m` (ranged main hand, 2 records):

- `npc.blueprints.droid.astromech_droid.short_range.weak_10m`
- `npc.exp.04.manaan.world_arc.imperial.mission_4.gunship_astromech`

`itm.npc.invisible.rifle_fakemelee` (ranged main hand, 2 records):

- `npc.flashpoint.manaan.shared.boss.hard.sairisi_security_droid_hard`
- `npc.flashpoint.manaan.shared.boss.sairisi_security_droid`

`itm.npc.custom.rifle.short_ranged_invis_orange_15m` (ranged main hand, 2 records):

- `npc.blueprints.droid.astromech_droid.short_range.weak_15m`
- `npc.daily_area.ord_mantell.basilisk_prototype.defense_droid_dirt_piles`

`itm.npc.custom.rifle.short_ranged_invis_orange_12m` (ranged main hand, 1 records):

- `npc.blueprints.droid.astromech_droid.short_range.weak_12m`

`itm.npc.custom.rifle.short_ranged_invis_red_12m` (ranged main hand, 1 records):

- `npc.blueprints.droid.probe_droid.short_range.weak_12m`

`itm.npc.invisible.saber_red` (ranged main hand, 1 records):

- `npc.alliance.legacy_reborn.story.darth_jadus`

## Issues 237 to 249

These are the gaps that remain after the fixes of 31 December 2026. Nobody has checked the fixes in the game yet.

### Not fixed

- **Hard mode boss (245).** The optional boss of Hammer Station exists only for hard mode, at level 55. OpenHero also places it in story mode, where it fights at the player's level.

### Partly covered

- **Exterior shot of the Esseles (244).** The talk with Ambassador Asara has a shot of the ship from outside. The area places the stage of this shot outside the ship, and OpenHero films it there. A scene's camera that has no floor within 25 m and is in no room now takes the lighting of its stage's room. That rule is inferred. The shot has not been seen in the game yet.
- **Unseen enemies (237).** It is not proven which cause the player met. These causes are closed:
  - The body of an enemy stayed behind when the enemy moved.
  - Only the weapon of an enemy could be drawn. The enemy now gets the stand-in figure.
  - The body of an NPC was removed before the NPC joined the fight. The NPC no longer joins.
  - A script turned an actor hostile whom a conversation had made. The conversation removes that body when it ends, so the actor now keeps its side.
  - An enemy fell through a hole in the floor. It now goes back to where it last stood. If it never stood anywhere, it goes back to its post and keeps the height of its post.
  - A helper character that is meant to be invisible fought as an enemy. The game data places 287 of them with a hostile faction. They now fight only when a mission, a script or a staged scene asks for it, or when they have a combat script of their own. A helper with a script of its own can therefore still be an enemy that nobody sees. The attacks of the last boss of the Star Fortress need one. Boss attacks that need a helper without a script may be missing.
- **Log line for unseen enemies (237).** The log names an enemy that stays unseen for 6 seconds while it fights or stands within 40 m of the player. The line gives its number, its record, its spawner and the reason. The check does not notice a body that is drawn fully see-through. It does not notice a practice enemy or a companion of which only the weapon is drawn. Stealth stays see-through on purpose.
- **Second Mandalorian group (246).** The group `enc_ironfist_guards` holds Ironfist's two men. Neither their encounter nor Ironfist's own is marked as active, so neither starts by itself. No script or mission names it. OpenHero now shows the two men while the mission shows Ironfist, on steps 4003 and 4004. All three also stay while a bonus mission still asks for Ironfist. This is an inference from where they stand and from the places that Ironfist's own encounter leaves empty. SWTOR's server decides it, and the client's data does not say how.
- **Animated placeables (247).** Doors, chests, turrets and ships with an animated model are now drawn, in about 3,300 places in 168 areas. They stand still in each state and change from one state to the next at once. The condition that hides an object from some players is only read for these objects. A scene hides every standing copy of an object it draws itself, and not only the nearest one. The effect on the frame rate has not been measured.
- **Voices (243).** The radio distortion is an approximation. The meaning of some tremolo and flanger settings is inferred. A helmet that is hidden or shown during a line changes the voice from the next line on. A companion's voice does not follow the helmet the player gave them.
- **Sounds (248).** An interface event's own later stop is not followed. Volume changes that do not go down to silence are not applied.
- **Effect pieces of placeables (244).** A scene can now show and hide the pieces of a placeable that are effects, such as the fire in the damaged hallway of the Esseles and the noise of the battle outside. The change lasts until another scene reverses it or the player leaves the area. It is not saved. The effect then runs by the same distances and restart times as every other effect of a room.
- **Effects of rooms and placeables (244).** Ordinary rooms now run the effects they place and the effect pieces of their placeables. This is not yet tested in the game. The colour override and the dynamic data of such an effect are not read. An effect on a moving platform stays where its spawner stands. An endless effect whose sound waits on one of its drawn parts stays silent when it starts out of earshot. Up to 64 effects are drawn and 10 are heard at once. An effect of a placeable that gives no distance runs within 100 m, and SWTOR uses 500 m.
- **Ships in effects (244).** Only the finest model is drawn. A model whose color changes as it plays keeps the simple material. See-through materials and model particles keep the old path as well.
- **Move points (238).** Characters that can fight do not walk to them. The Padawans run at 5.5 m per second, which is inferred. They have 5 seconds and disappear after about 27 m, before they reach their points.
- **Hidden enemy groups (246).** A group that only a mission, ability or conversation script brings is now hidden from the start too, by the rule in the next entry. The choice of the 14 events that count as something the player does is inferred.
- **People who are not there from the start.** A lone spawner starts only when its record says so. A group starts only when its encounter is marked as active and a member's spawner says so. This rule comes from what the authors of a third-party server emulator observed on the real servers. It is not read from the client. OpenHero now hides the spawners and groups that do not start, unless a mission step or a script brings them. That includes old trainers and vendors, test characters and event bosses. The rule has not been seen in the game yet. The example program `waiting_group_census` lists every record of each class. These stay in sight although the real servers leave them out or may leave them out:
  - Members of a started group who join later, usually when the group is attacked. The census of 2026-12-31 found 4,894 places of this kind in 272 areas. Nothing in OpenHero brings them yet.
  - Members of a started group whose own spawner does not start. Some of them start with a phase of the area, and OpenHero does not know which ones. There are 492 such places.
  - Groups of which a script brings one member or only the nearest copy, and groups that a timer or an arrival brings.
  - The bosses and enemies of operations for which the data names nothing that brings them.
  - Characters who talk and stand nowhere else in their area, when no mission step decides about them. There are 55 such records with 69 places.
  - Vendors in an area where no other vendor stands.
  - A group that some mission has the player defeat or meet, when no script of the area brings it. The census found 61 such records. The same goes for a group with somebody a mission asks for who stands nowhere else in the area. Scripts of abilities bring many of these, and the player casts the ability with a mission item. OpenHero does not run such scripts yet. Examples are the cloaked men of `task_force_disguises` on Balmorra and the last boss of the Station 256 uprising.
  - Terminals of speeders.
  - A group that a mission phases, while a mission asks for one of its people.
- **Groups that an area script brings after a saved game (246).** What scripts did is not saved. A group that a mission names is shown again when the player comes back on that step. A group is not, when the mission only names a person in it. The script then has to run again. This concerns 158 groups. An example to test is the ghost of `force_legacy` on Onderon, step 6.
- **Hidden placeables (246).** Their lamps stay lit. A script that names a placeable's spawner does not reach the placeable.
- **Room light (247).** Lifts and other moving placeables have no room light of their own.
- **Sky models (239).** See-through, unlit and `Rock` models stay flat.

- **Hidden people that a mission asks for (246).** The census found 362 records that a mission asks for, that are hidden, and that only a script of the area brings. OpenHero runs the kinds of events these scripts wait for. The scripts were not played through one by one. If such a script does not run, the player cannot finish that mission step.

### Inferred rules

- The effect that aims at `fx_target_hyperspace` in the talk with the transport droid is not missing (244). The game's data marks this action as left out, and OpenHero leaves out every action with that mark.
- The enemies with the lowest level in a flashpoint's spawner are the ones for story mode (245).
- The Imperial cruiser stands outside the bridge window of the Esseles until the player plots the course at the navigation terminal (247). A player confirmed from SWTOR that it is there on arrival. The game data names nothing that makes it arrive, so `data/quests/phases.txt` holds this as an exception. The ship `brentaal_star` on the Black Talon follows the same pattern and has the same kind of exception, up to step 3 of either ending. A player remembers that it is there on arrival.
- A room only has a window when it calls itself outdoor, has no sun, has a doorway, lists visible rooms and is at most 200 m across (247). The 200 m limit is chosen and not read from the data.
- An animated placeable that stands still is turned by half a turn from the way its file stores it (247). The collision models of three ships agree with this.
- A room lighting scheme with three colors ignores its ramp texture (247). 156 schemes change with this, and most get darker. The lit side goes from 1.0 to 0.75.
- The zoom values for each weapon come from a calculation (241).
- The place where a blade starts is measured on a circle of 13.5 mm (240).

## Bug list 6

These are the gaps that remain after the fixes of 1 January 2027 for the sixth bug list. Nobody has checked the fixes in the game yet.

### Requests made after the first test

Faces, shields, melee swings, interface presets and landing sounds were added later on 1 January 2027. Nobody has checked them in the game yet.

- **One-piece characters** such as Arcann and Valkorion now keep their full texture size. OpenHero's shader for them still differs from SWTOR's in these points: how far light wraps around skin, how shadows are lifted, when a highlight is cut off, where the skin factor applies, the order of the highlight and the rim light, the strength of flushed skin, and the color ramp of hair.
- **Shields of the Knights of Zakuul** sit on a mirrored bone. How SWTOR reads that bone was inferred.
- **One Melee Swing per Click** uses three chosen numbers. A later click counts for 1.5 seconds, a target may move 2 metres beyond the range, and the off-hand weapon strikes with the last swing.
- **Directional Melee Swings** uses swings that were sorted by measuring the average male body only. Four swings are other cuts played backwards: the double-bladed lightsaber's swing to the upper right, and the swings with two lightsabers to the right, the upper right and the upper left. Vibroblades and other weapons are not covered.
- **Landing sounds of bodies and of parts cut off them** always use SWTOR's sound of a body on stone, because OpenHero does not know what a floor is made of. The speed of 1.2 metres per second from which a fall is heard, the pause of 0.3 seconds between sounds and the loudness of small parts were chosen. Weapons that fall out of a hand make no new sound.
- **Interface presets for each combat style** share the sizes of windows and the setup of the menu bar. Changes to a layout that were never saved are lost when the style changes to another preset.

- **One Shot per Click** was not seen in the game yet.
  - Each shot plays the part of the burst's animation around one of its shots. An animation can have fewer shots than the attack has hits. It then starts again with its first shot.
  - An animation that has no note for a shot plays as a whole each time.
  - With two pistols, the shot of the other hand has no bolt if the animation gives it a note of its own.
  - At a very low frame rate the next shot can begin before the last one has left, and that bolt is missing.
  - The kick of the camera and the spread of the crosshair come with every shot, so they are stronger than in a burst.
  - The time of the animation before a shot (0.08 seconds), the time after it (0.35 seconds) and the fades were chosen.

### Requests made after the second test

- The corrected glow of the lightsaber smear was not seen in the game. The marks on bodies and walls that blend with the picture, the target ring and the mission markers still write their opacity as the amount of bloom.
- With One Melee Swing per Click, the swings of an attack that landed no hit by its roll are now made and deal no damage.
- Swings Hit Every Enemy works only for the player. It does not count for area attacks, for attacks with a cast time, or farther than 25 m from the camera. A touched enemy takes only the direct damage, without off-hand damage, stuns or lasting effects. Blades that cross do not stop each other. Bare fists touch nobody.
- Inferred: a weapon that is no lightsaber reaches from the hand along the longest side of its model. A strike on the same enemy counts again after three quarters of the time between two swings.

### Scripts of characters and enemies

The script that a spawner gives its character now runs. `RUN_SCRIPTS` in `crates/viewer_area/src/hydra/owners.rs` switches this on. A condition that OpenHero cannot work out no longer stops a script. The user decided this, because a block from a script that runs is preferred to one from a script that does not run. The log writes a line that starts with `scripts:` for each action that shows, hides or moves somebody, changes their side or changes a mission.

- **Actions that are not supported.** The counts come from 2,086 scripts: Set Control State 82, Set Warzone Timer 71, Set Game State 43, Start Raid Event 38, End Raid Event 34, End Warzone 32, Add Score 22 and Set Score 16. Register As Warzone Mapnote, Disable Backfilling and Apply Raid State appear 7 times or less each. Achievement Event (52) is only logged.
- **Events that never happen.** ArbTimer 229, ArbScore 151, ArbGameState 45, ArbControlState 37, Heartbeat 18, GlobalHeartbeat 8, ArbCounter 6 and ArbShutDownWarzone 6.
- **Events from the player's own abilities** do not reach a script. Missions in which the player uses a cure, a scanner or a serum on somebody probably still do nothing.
- **Characters who fight** do not walk to move points and do not turn. This is why some reinforcements stay where they appear.
- **Characters who cannot fight** do not use abilities from scripts, and script animations do not play on them.
- **Abilities from scripts** mostly show no effects of their own. Abilities that they set off are not loaded. The lasting looks that a character gives itself as it appears are the exception. Whoever adds the effects later must leave those looks out, or they play twice.
- "Play Appearance" outside a staged scene probably does nothing. "Has Effect" on a character and "Is Attack Wave" cannot be worked out, so their actions run. "Is Active" on a placed name looks at the first copy.
- A character whom a script shows again gets no second "On Spawn". Actions of a fallen character that were waiting still run.
- The check for a combat script of an invisible helper and the check for a walk path at spawn read only the top of a spawner's record, where the script never lies. Widening the first one could turn invisible helpers hostile.
- A prisoner on Hoth (`prisoner_extraction`) or a worker on Taris (`the_junction`) can count more than once when the player talks to them again before they leave. That takes about 12 and 5 seconds.
- 45 scripts hide their own character as it appears and 54 do so as a fight starts. The places with the highest risk are the Esseles, the Foundry, Colicoid War Games, Captain Jesh on Quesh, the prisoner extraction on Hoth, the junction on Taris and the Shroud finale on Nar Shaddaa.
- The census of groups that wait for a script was compared in one area only.
- Inferred: a script's "On Spawn" runs when the body of a distant character is first made. A missing toughness counts as 3. An ability that the simulation refuses is carried out directly. A comlink line whose speaker is absent is heard at the player.

These 86 scripts change a mission. Some are listed twice because they use two events. The names leave out `hyd.`.

- **On Interact (16), run now:** `location.priority.gear.` and `qtr.1x6.endgame.`, each with `imperial.inst_gear_vendor_{agent,hunter,inquisitor,warrior}` and `republic.inst_gear_vendor_{consular,knight,smuggler,trooper}`.
- **On Converse (13), run now:** `alliance.alderaan.vector.inst_talk_to_vector`, `alliance.camp.felix.inst_talk_with_felix`, `alliance.voss.ashara.inst_talk_to_ashara`, `exp.seasons.02.ep_08.companion_bonus.jorgan`, `location.balmorra_republic.class.smuggler.camp_vigil.inst_corrupt_{cantina,depot,hq}_guard`, `location.hoth.bronze.republic.prisoner_extraction.inst_prisoners`, `location.taris.class.jedi_wizard.the_junction.inst_rescue_worker`, `location.taris.class.jedi_wizard.the_junction.inst_rescue_worker2`, `test.quest_utility.belsavis.teleporters.debug_{imperial,republic}_shuttle_to_surface`, `test.users.jesse.regression.wizzard.inst_quest_giver`.
- **On Death (6), run now:** `exp.seasons.01_bonuses.ep_14_factory_recall.inst_skytrooper`, `exp.seasons.02_uprisings.hoth.firefrost.inst_forge_master`, `location.flashpoint.imperial.revan.multi.inst_revan`, `operation.oricon.palace.enemy.boss.dread_council.inst_holocron`, `qtr.daily.czerka.enemy.boss.inst_dianoga`, `test.rickb.pvp_test.inst_initiator`.
- **On Enter Combat (3), run now:** `location.flashpoint.shared.colicoid_war_game.enemy.inst_annihilator_holo_1` and `_2`, `location.war_world.quesh.bronze.republic.extracting_the_scientist.inst_captain_jesh`.
- **On Use (3), run now:** `exp.01.bothawui.class.jedi_consular.long_left_behind.inst_custodian_pusher`, `exp.01.makeb.world_arc.imperial.hub_2.revenge_of_the_archon.inst_archon_globe_panel_1` and `_2`.
- **On Spawn (1), runs now:** `exp.macrobinoculars.roth.multi.nar_shaddaa.shroud_finale.inst_holo_shroud_replicators`.
- **On Enter (1), a volume's script that ran before:** `exp.seasons.02.ep_08.companion_bonus.jorgan_trigger`.
- **On Custom (46), run only when something sends their event:** `event.bounty_hunting.investigation.inst_{alderaan,coruscant,dro,hutta,nar,ord_mantell,tatooine,voss}_shady_character`, `event.rakghoul.quest_1.inst_rakghoul_cure`, `exp.02.rishi.class.jedi_knight.the_scars_we_bear.inst_fever_cure`, `exp.02.rishi.world.hub_1.beasts_burden.inst_beast`, `exp.seasons.02.ep_04.inst_power_cells`, `exp.seasons.02.ep_08.companion_bonus.{bowdaar,kaliyo,nico,pierce,qyzen,yuun}`, `flashpoint.star_fortress.reactor_observation.inst_holo_exarch_taunt`, `generic.aoe_tag_all.inst_aoe_tag_all`, `location.alderaan.bonus.imperial.demoralize_and_demolish.inst_restoration_droid_01` and `_02`, `location.alderaan.bronze.imperial.boiling_blood.inst_sabas_killik_minder`, `location.balmorra_republic.world.exit_strategy.inst_resistance_controlled_droid`, `location.belsavis.class.spy.legerdemain.inst_spawn_scorpio_security_droid`, `location.belsavis.world.republic.riot_control.inst_kelsa_generator_fix`, `location.flashpoint.imperial.revan.multi.inst_revan`, `location.flashpoint.raid.eternity_vault.enemy.difficulty_1.boss_gharj.inst_gharj_encounter`, `location.flashpoint.raid.eternity_vault.enemy.difficulty_1.boss_silentior.inst_silentior_encounter`, `location.flashpoint.raid.eternity_vault.puzzle.rakata_obelisk.inst_treasure_chest`, `location.korriban.class.sith_warrior.the_final_trial.inst_entombed_warrior_controller`, `location.nar_shaddaa.class.trooper.overloaded.inst_andrik_battle`, `location.pvp.warzone.arena.gamemaster`, `location.pvp.warzone.vandin.gamemaster_vandin`, `location.tatooine.bronze.imperial.artificial_intelligence.droid`, `location.tatooine.bronze.imperial.core_subversion.inst_coresubversion_buff`, `location.war_world.quesh.world.republic.reclaiming_quesh.inst_poisoned_worker`, `location.war_world.quesh.world.republic.venom_safeguards.inst_poisoned_miner`, `operation.deepstation.boss.lady_dominique.inst_dominique`, `operation.oricon.palace.enemy.boss.dread_council.inst_holocron`, `operation.rishi.enemy.boss.pirate_queen.inst_treasure_chest`, `qtr.1x1.raid.karaggas_palace.enemy.boss.boss_3_kintan.inst_boss_enc`, `qtr.1x2.daily.the_black_hole.imperial.no_trace_left.inst_scannable_target`, `qtr.1x2.event.imperial.daily.blood_sample.inst_serum`, `qtr.daily.czerka.enemy.boss.inst_dianoga`, `test.sslama.custom_plague`.

### Objects, doors and ships

- An object runs the script of its spawner. That script replaces the object's own one when it has an event for use, loot or the floor. This is inferred.
- An object that is destroyed by its use never runs its use script. "On Use" scripts ignore the times of their actions.
- One use counts once for a mission task. For these 7 objects the data did not settle whether the use and the script count the same thing: `security_console_plc` on Ziost, `starfighter` and `starfighter_repship` on the Esseles, `core_security_controls`, `door_override` on Ilum, `turret_base` and `wonkavator_museum_horizontal_up`. The records of 12 missions were cut off in the dump, and their hooks were matched by wording.
- The Imperial boarding pods snap open without their movement. The end of the hum of a crashed pod's force field was not traced. A volume whose scope ends with its deactivation and that has no timer runs each group of actions once for each visit to the area. This is inferred.
- "Set Active" on a placeable reaches every copy of a record and not one instance.
- A placeable is hidden with the room that holds it. One that stands in two rooms or in a sky room always shows. This is inferred. Moving placeables and lifts ignore rooms, and the effects of placeables were not checked against rooms.
- A scene's ship waits unseen until its scene. A ship that gets its look late may stay unseen. The direction of the bow of `brentaal_star` is unknown.

- The condition on a spawner now decides for every placed object whether the player sees it. Before, it did so only for objects that move. This hides the speed boosts and the extra bind points of SWTOR's challenge characters, which OpenHero does not have. A census of 752 conditions found one that cannot be worked out, `spn.exp.01.makeb.buff.gsi_terminal`, and that object stays visible. The census did not include missions, so nobody has checked the objects of each mission.
- The script of a phase now gets "On Phase Needs Continue" as the player goes in, after "On Enter". SWTOR sends it after the loading screen. Sending it also to a player who walks into a part of an area is inferred. One that would move the arriving player is left out.
- "Start Fallen Empire (Level 60)" was checked up to the first conversation with the data. Nobody has played the chapter, and its later scripts were not checked.

### People and missions

- A group that is placed once and is called as the "nearest copy" is hidden until it is called. About 129 records are called only this way. This is inferred.
- A group that reaches its move point turns the way the point faces. This is inferred. The map's pins may not follow somebody who walks.
- Characters have the size from their record times the size of their species. The walk speed, the placing of the feet, the portraits and the companion preview ignore it. The player's own species size is not applied. Seated speakers were not checked.
- **Mission markers.** The "already done today" icon and the kind for events are missing. Requirements of class, faction and legacy are not checked. A marker does not pulse. Missions far below the player's level are still on the map. Two class missions without a story mark now show a gold marker. The width of 0.48 m and the height above objects are inferred. No conversation that gives the mission of Senator Doli Bur was found.

### Holograms and glow

- The glow around a hologram is weaker than in a picture of SWTOR, mostly at a distance. The cause is unknown. OpenHero adds light in linear space and SWTOR adds stored values, so soft light rays stay a little brighter and bluer.
- Whether a hologram in SWTOR shadows itself is unknown. OpenHero draws no sun shadow and no ambient occlusion on it.
- The opacity of 0.6, the source of the inner lines and the weights of the blur passes are inferred. A character in the world who looks like a hologram stays opaque with blue light on top, which is inferred too.
- Effects that paint only their caster are now drawn. About 280 effects do this, such as stealth, shields and boons, so some may glow that did not before. 207 effects that paint only the target are still not drawn. The mark of a critical hit with a lightsaber is one of them.
- No source of the look was found for these, and they may be solid: the Yavin ghosts, the Voss ghosts, the Soa projections, the holo droids of Asation, the annihilators of Colicoid War Games, three sizes of holo dancers, `holo_2` to `holo_7` on Mek-Sha except `holo_6`, and `theron_shan_holo`. The list is not complete, because 622 records were searched by name.
- Six hologram exarchs of the Star Fortress get their look from a script. It does not follow one who cannot fight.
- Looks that depend on a condition, looks that another effect calls and effects as somebody appears are not supported. SWTOR's other hologram colors are not supported. Hologram statues of the Consular story, hologram companions and calls at ships and terminals outside conversations were not checked. 39 holocall roles with a broken mark are skipped.
- The wider bloom changes everything that glows.
- Kilran's outfit matches his record. A video shows a different one, which is probably older.

### Glow on usable objects

- Harvesting nodes do not pulse. The separate "usable" effect of some records does not play. SWTOR's list of objects that can always be talked to is not read. Objects without an entry for use cannot glow. Characters under the mouse have no scan lines.
- All objects pulse in step, and in SWTOR each starts at its own moment. The glow ignores holes that a texture cuts out.
- Usable objects are drawn one by one. The cost in frame rate and loading time has not been measured.

### Effects and hits

- The yellow glow on the bridge was the gunfire of the Imperial cruiser. This comes from the data and the code, and the fault was not reproduced. The rule for effects that the budget refuses is inferred. 206 effects hang a piece on a light or a projector that can still be refused. Other effects were not checked by numbers.
- Sparks appear where the weapon touches. SWTOR puts them on the chest, so this differs on purpose. An impact of a melee attack, with its sound, waits until the blade reaches the skin or the blow of the clip lands, and at most 1 second. The effects that play as an ability ends can take the touch up to 3 seconds after its use. Both limits are inferred. Effects on the whole body (Rupture, Hew, Gore, Execute and Impale) keep their sparks on the chest. So does a shot without a point on the skin. The cost of each hit has not been measured.
- A double-bladed lightsaber has no point named `fx_clash`. Effects that ask for it use the point of its first blade. This is inferred.
- In one run of trace 27 the hand of a blocking character moved 0.60 m in one frame, while the computer was busy. 33 other runs did not show it, and the cause is unknown.

### Blocks in action mode

- A lightsaber turns blocked bolts aside without returning damage. OpenHero's own plain bolts and scripts that do not know a deflection still fly to the chest.
- The clash sound and the sparks of a blocked melee hit play when and where the drawn weapons touch. So do the short stop and the camera kick of a Perfect Block, and the attacker reels from then on instead of breaking off the swing. The simulation still staggers the attacker at once. The weapons are followed from 0.15 seconds before the swing lands. Weapons that do not touch, such as those of fighters who stand far apart or a beast's claws, clash when the swing lands, and up to 0.15 seconds later while they still close in. The start of the block itself still comes from the mark in the attacker's clip, or from 0.3 seconds after the hit when the clip has none. The distance of 0.1 m that counts as a touch is chosen. A swing that lands sooner than 0.3 seconds meets the block about 0.1 seconds late.
- The short stop of a Perfect Block starts when a shot is fired and not when it arrives. A Perfect Block that shares a movement already under way looks like an ordinary block.
- Inferred: a block meets the blow 0.3 seconds into its clip, and a deflection after 0.25 seconds. An ordinary block from the side shows at 60% strength, because SWTOR has one clip for both kinds. The timing was read on one body type.

### Older code that was not audited

- The drawing of Force ghosts and of stealth.
- The staged scenes of enemies, except for the rule that they share with the script runner.
- The path that uses an ability for a script without a character of its own.
