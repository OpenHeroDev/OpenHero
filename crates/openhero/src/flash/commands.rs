//! Scaleform `ExternalInterface` command dispatch (`cmd*`) into Bevy game state.

use bevy::prelude::*;
use flash_hud::Value;

use super::exit_prompt::{self, Question};
use super::{Overlay, PLAYER_ID, SLOT_ABILITY, flytext_ui, inventory_ui};

/// The host toggle a HUD window's close reports to. The HUD names its windows
/// in `as.Loader.MainHudLoader.m_mainHudInstance._newWindows`, and a longer name
/// turns up for some builds, so the exact names are matched first and a broad
/// match catches the rest. Every toggle the host opens a window with is listed,
/// so closing a window by its X leaves its toggle off and the first press of the
/// hotkey opens it again.
fn closed_window_toggle(key: &str) -> Option<&'static str> {
    let key = key.trim().to_ascii_lowercase();
    let exact = match key.as_str() {
        "charactersheet" | "charactersheetwindow" | "disciplines" | "disciplineswindow" => {
            Some("char_sheet")
        }
        "inventory" | "inventorywindow" => Some("inventory"),
        "abilities" | "abilitieswindow" | "abilitywindow" => Some("abilities"),
        "log" | "logwindow" | "missionlog" | "missionlogwindow" | "missionswindow" => {
            Some("mission_log")
        }
        "ship" | "shipwindow" | "shipsheet" => Some("ship"),
        "crewskills" | "crewskillswindow" | "crewskillwindow" => Some("crew_skills"),
        "preferences" | "preferenceswindow" | "options" | "optionswindow" => Some("prefs"),
        "worldmap" | "worldmapwindow" | "mapwindow" => Some("map"),
        "layoutwindow" | "layouteditor" | "layouteditorwindow" => Some("layout"),
        _ => None,
    };
    if exact.is_some() {
        return exact;
    }
    if key.contains("character") || key.contains("discipline") {
        Some("char_sheet")
    } else if key.contains("inventory") {
        Some("inventory")
    } else if key.contains("abilit") {
        Some("abilities")
    } else if key.contains("log") || key.contains("mission") {
        Some("mission_log")
    } else if key.contains("ship") {
        Some("ship")
    } else if key.contains("crew") {
        Some("crew_skills")
    } else if key.contains("prefer") || key.contains("option") {
        Some("prefs")
    } else if key.contains("worldmap") || key == "map" {
        Some("map")
    } else if key.contains("layout") {
        Some("layout")
    } else {
        None
    }
}

/// The event that closes a window which the movie draws itself. Escape and the
/// window's key send it too. After a click on the X without it, the files of
/// the window stayed in memory.
fn closed_event(toggle: &str) -> Option<&'static str> {
    match toggle {
        "mission_log" => Some("onChangedMissionLogEnabled"),
        "ship" => Some("onChangedShipSheetEnabled"),
        "crew_skills" => Some("onChangedGuiCrewSkillsEnabled"),
        _ => None,
    }
}

#[derive(bevy::ecs::system::SystemParam)]
pub(super) struct CommandContext<'w> {
    pub virtual_room: Option<ResMut<'w, crate::portrait::VirtualRoomState>>,
    pub vendor: ResMut<'w, super::vendor::VendorSession>,
    pub purse: ResMut<'w, super::currencies::Purse>,
    pub pending_rewards: ResMut<'w, super::mission_reward::PendingRewards>,
    pub taxis: Option<ResMut<'w, crate::taxi::Taxis>>,
    pub quest_index: Option<ResMut<'w, crate::QuestIndex>>,
    pub install: Option<Res<'w, viewer::SharedInstall>>,
    pub catalog: Option<Res<'w, viewer::SharedCatalog>>,
    pub active_companion: Option<ResMut<'w, crate::companions::ActiveCompanion>>,
    /// Window mode, resolution, vertical sync and the frame rate limit.
    pub display: ResMut<'w, viewer::display::Display>,
    pub save_menu: Option<ResMut<'w, crate::save_menu::SaveMenuState>>,
    pub giving: ResMut<'w, super::gifts::Giving>,
    pub walk: Option<Res<'w, viewer::Walk>>,
}

fn arg_u32(v: &Value) -> Option<u32> {
    match v {
        Value::Number(n) if n.is_finite() && *n >= 0.0 => Some(*n as u32),
        Value::String(s) => s.trim().parse::<u32>().ok(),
        _ => None,
    }
}

fn arg_i32(v: &Value) -> Option<i32> {
    match v {
        Value::Number(n) if n.is_finite() => Some(*n as i32),
        Value::String(s) => s.trim().parse::<i32>().ok(),
        _ => None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum VendorUseRoute {
    Buyback(u32),
    SellBag(u32),
}

fn vendor_use_route(
    vendor: &super::vendor::VendorSession,
    inventory: &inventory_ui::PlayerInventory,
    item_id: u32,
) -> Option<VendorUseRoute> {
    if !vendor.open {
        return None;
    }
    if vendor.is_buyback_ui_id(item_id) {
        Some(VendorUseRoute::Buyback(item_id))
    } else if inventory
        .bag
        .iter()
        .take(inventory.bag_capacity.min(inventory_ui::BAG_STORAGE))
        .flatten()
        .any(|it| it.id == item_id)
    {
        Some(VendorUseRoute::SellBag(item_id))
    } else {
        None
    }
}

/// Uses a bag item whose turn has come in the tactical style's line. Unlike
/// `cmdUseItem`, a click in the bag, it never sells, loots, gives or equips.
pub(super) const USE_LINED_UP_ITEM: &str = "openheroUseLinedUpItem";

/// Tells the player in chat why something did not happen.
pub(super) fn warn_player(o: &Overlay, text: impl Into<String>) {
    o.thread.invoke(
        "addChatMessage",
        vec![
            Value::Number(0.0),
            Value::Number(f64::from(0xFF6666u32)),
            Value::String(text.into()),
        ],
    );
}

/// The companion that is out, and its brain.
fn companion_of(game: &crate::Game) -> Option<(play::EntityId, &sim::ai::CompanionBrain)> {
    let id = game.world.unit(crate::PLAYER)?.companion?;
    Some((id, game.world.unit(id)?.companion_brain.as_ref()?))
}

/// The extra combat rule an option id such as `openhero_action_dodge` names.
fn action_rule_of(id: &str) -> Option<input::options::ActionRule> {
    id.strip_prefix("openhero_")
        .and_then(input::options::ActionRule::from_key)
}

/// Why the combat style, discipline, choices or loadout cannot change now.
pub(super) fn kit_locked(game: &crate::Game) -> Option<&'static str> {
    let me = game.world.unit(crate::PLAYER)?;
    if !me.alive() {
        Some("You cannot change that while defeated.")
    } else if me.in_combat || game.world.in_combat(crate::PLAYER) {
        Some("You cannot change that during combat.")
    } else {
        (me.caster.activating.is_some() || game.interact_channel.is_some())
            .then_some("You are busy.")
    }
}

/// Has the weapon, bar and windows follow a change of combat style,
/// discipline or loadout.
fn rebuild_kit(
    commands: &mut Commands,
    o: &mut Overlay,
    inventory: &mut inventory_ui::PlayerInventory,
) {
    o.last_discipline = None;
    o.last_ability_tree = None;
    inventory.dirty = true;
    commands.insert_resource(crate::LoadoutRequest);
}

/// Puts on all that `kit` was saved with.
fn put_on(
    commands: &mut Commands,
    o: &mut Overlay,
    game: &mut crate::Game,
    inventory: &mut inventory_ui::PlayerInventory,
    kit: &crate::charselect::LoadoutSlot,
) {
    let gameplay = &mut game.menu.gameplay;
    let before = gameplay.chosen().advanced;
    (gameplay.loadout, gameplay.discipline) =
        crate::charselect::indices_for_keys(&kit.loadout_key, &kit.discipline_key);
    gameplay.utilities = kit.utilities;
    if gameplay.chosen().advanced != before {
        // Not every style can stay in stealth.
        game.world.set_stealth(crate::PLAYER, false);
    }
    game.bar_layout = crate::charselect::bar_of(kit);
    inventory.wear(kit.gear.clone());
    if let Some(outfit) = kit.outfit {
        super::outfitter::show_outfit(outfit);
    }
    crate::charselect::save_loadouts(game);
    rebuild_kit(commands, o, inventory);
}

/// Fights as discipline `di` of class kit `li`. One of the active combat style
/// starts with its own choices; another style comes back as it was left. With
/// `any` discipline, it is the one that style last used.
pub(super) fn choose_kit(
    commands: &mut Commands,
    o: &mut Overlay,
    game: &mut crate::Game,
    inventory: &mut inventory_ui::PlayerInventory,
    (li, di): (usize, usize),
    any: bool,
) {
    let style = input::options::DISCIPLINES[li][di].advanced;
    if crate::charselect::origin_key()
        .is_some_and(|origin| !super::discipline::style_matches_origin(origin, style))
    {
        return;
    }
    let mut fresh = game.menu.gameplay;
    fresh.reset_utilities();
    let bare = crate::charselect::bare_kit(li, di, fresh.utilities);
    if game.menu.gameplay.chosen().advanced == style {
        let gameplay = &mut game.menu.gameplay;
        if !any && (gameplay.loadout, gameplay.discipline) != (li, di) {
            (gameplay.loadout, gameplay.discipline) = (li, di);
            gameplay.reset_utilities();
            crate::charselect::keep_active_kit(game);
            rebuild_kit(commands, o, inventory);
        }
        return;
    }
    if crate::story::current_toon().is_none() {
        // A practice session tries out any style.
        put_on(commands, o, game, inventory, &bare);
        return;
    }
    match crate::charselect::take_style(game, style, inventory.worn_gear()) {
        Ok(back) => {
            let mut kit = back.unwrap_or_else(|| bare.clone());
            if !any && kit.discipline_key != bare.discipline_key {
                kit.discipline_key = bare.discipline_key;
                kit.utilities = bare.utilities;
            }
            put_on(commands, o, game, inventory, &kit);
        }
        Err(why) => warn_player(o, why.text()),
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn drain_hud_commands(
    commands: &mut Commands,
    o: &mut Overlay,
    game: &mut crate::Game,
    flytext: &mut flytext_ui::FlytextState,
    inventory: &mut inventory_ui::PlayerInventory,
    ctx: &mut CommandContext,
) {
    super::script_items::apply(o, inventory, ctx);
    super::mail_ui::sync(o);
    // Slot clicks and preference changes the HUD sent back.
    // The docked Bevy windows send the same commands (`sheet_ui`).
    let mut sent = std::mem::take(&mut o.local_commands);
    sent.extend(o.thread.take_commands());
    // One click may send both `cmdCompanionQuickslotPressed` and
    // `cmdUseAbility`, so the press is made once, after the commands.
    let mut companion_press = None;
    for (name, args) in sent {
        // A mission is only abandoned with a gamepad after a question.
        let Some((name, args)) = super::input::settle_quest_command(&o.thread, name, args) else {
            continue;
        };
        // Character select's own (`cssSelect`, `login`, ...) and the
        // creator's go to them.
        if crate::charselect::take_command(&name, &args)
            || super::outfitter::take_command(&name, &args)
            || super::destroy::take_command(&name)
            || super::galaxy_map_ui::take_command(&name, &args)
        {
            continue;
        }
        if super::mail_ui::take_command(o, inventory, ctx, &name, &args) {
            continue;
        }
        // The Collections window's inspect and claim buttons.
        if super::collections::take_command(&name, &args) {
            continue;
        }
        let first = args.first().and_then(|v| match v {
            Value::Number(n) => Some(*n),
            Value::String(s) => s.parse::<f64>().ok(),
            _ => None,
        });
        match (name.as_str(), first) {
            ("cmdUseQckLink", Some(n)) if (1.0..=72.0).contains(&n) => {
                let idx = (n as usize) - 1;
                if idx < game.bar.len() {
                    game.hud_clicks.push(idx as u8);
                }
            }
            ("cmdUseAbility" | "cmdAbilityActivate", Some(n)) => {
                let want = n as u32;
                if let Some(idx) = game.bar.iter().position(|a| ((a.0 as u32).max(1)) == want) {
                    game.hud_clicks.push(idx as u8);
                } else if companion_press.is_none() {
                    companion_press = companion_of(game)
                        .and_then(|(_, cb)| super::companion_ui::ability_in_args(cb, &args[..1]));
                }
            }
            // A buff right-clicked in the player's tray: the tray's effect
            // number (`IconButtonIdEffect.onRightMouseRelease`).
            ("cmdRemoveEffect", Some(n)) if n >= 0.0 => {
                game.hud_cancel_effects.push(n as u32);
            }
            ("cmdActivateVirtualRoom", _) => {
                let rtt = match args.first() {
                    Some(Value::String(s)) => s.as_str(),
                    _ => "rtt_csheet_pc",
                };
                // SWTOR's own character sheet movie opens for one frame while
                // the HUD settles, and asks for its preview then. OpenHero
                // shows its own sheet (`sheet_ui`), so that one is refused.
                if rtt.eq_ignore_ascii_case("rtt_csheet_pc") {
                    info!("virtual room: the closed character sheet's preview is not drawn");
                } else if let Some(vr) = &mut ctx.virtual_room {
                    let size = match (args.get(1), args.get(2)) {
                        (Some(Value::Number(w)), Some(Value::Number(h)))
                            if w.is_finite() && h.is_finite() && *w > 0.0 && *h > 0.0 =>
                        {
                            Some((*w as f32, *h as f32))
                        }
                        _ => None,
                    };
                    // Drawn at its size on screen: the movie's units times
                    // the preview's scale on the stage (SWTOR scales its
                    // windows with the window's height and the HUD scale).
                    let scales: Vec<f64> = o
                        .thread
                        .inspect_ui(Some("virtualRoomContainer".into()))
                        .iter()
                        .map(|e| e.scale)
                        .filter(|s| s.is_finite() && *s > 0.05)
                        .collect();
                    let scale = scales
                        .iter()
                        .copied()
                        .reduce(f64::max)
                        .map_or(o.size.1 as f32 / 720.0, |s| s as f32);
                    vr.activate(rtt, size, scale);
                }
            }
            // OpenHero's own character sheet and wardrobe keep the preview
            // while they show it.
            ("cmdDeactivateVirtualRoom", _) if o.char_sheet_open || o.wardrobe_open => {}
            ("cmdDeactivateVirtualRoom", _) => {
                if let Some(vr) = &mut ctx.virtual_room {
                    vr.deactivate();
                    // A weapon drawn for the preview is put away with it.
                    if std::mem::take(&mut vr.weapon_drawn) {
                        game.holster = true;
                    }
                }
            }
            ("cmdRotateVirtualCamera", _) => {
                if let Some(vr) = &mut ctx.virtual_room
                    && let Some(Value::Number(delta)) = args.get(1)
                {
                    vr.rotate(*delta as f32);
                }
            }
            ("cmdPreviewerLeftMouseDrag", _) => {
                if let Some(vr) = &mut ctx.virtual_room {
                    let dx = match args.get(1) {
                        Some(Value::Number(n)) => *n as f32,
                        _ => 0.0,
                    };
                    let dy = match args.get(2) {
                        Some(Value::Number(n)) => *n as f32,
                        _ => 0.0,
                    };
                    vr.drag(dx, dy);
                }
            }
            ("cmdPreviewerMouseScroll", _) => {
                if let Some(vr) = &mut ctx.virtual_room
                    && let Some(Value::Number(delta)) = args.get(1)
                {
                    vr.scroll_zoom(*delta as f32);
                }
            }
            ("cmdPreviewerResetTransforms", _) => {
                if let Some(vr) = &mut ctx.virtual_room {
                    vr.reset();
                }
            }
            ("cmdPreviewerToggleWeapon", _) => {
                // The character draws or puts away their weapon, and keeps
                // it so while the preview turns, zooms or changes outfit.
                if let Some(vr) = &mut ctx.virtual_room {
                    vr.weapon_drawn = !vr.weapon_drawn;
                    game.holster = true;
                }
            }
            ("cmdDragIconBeginWithAdditionalID", Some(additional_id)) => {
                let item_spec = args
                    .get(1)
                    .and_then(arg_u32)
                    .unwrap_or(additional_id as u32);
                let src_target = args.get(2).and_then(arg_u32).unwrap_or(0);
                let id_u32 = additional_id as u32;
                o.drag_begun_at = Some(std::time::Instant::now());
                if src_target == flash_hud::hsl_enums::CON_DRAGGER_VENDOR_SALE {
                    if let Some(offer) = ctx
                        .vendor
                        .find_offer(item_spec)
                        .or_else(|| ctx.vendor.find_offer(id_u32))
                    {
                        o.drag_source = Some((offer.ui_id, src_target));
                        o.thread.invoke(
                            "setDragger",
                            inventory_ui::PlayerInventory::dragger_args_for_item(&offer.item),
                        );
                    } else {
                        o.drag_source = Some((id_u32, src_target));
                    }
                } else if src_target == flash_hud::hsl_enums::CON_DRAGGER_VENDOR_BUYBACK {
                    if let Some(item) = ctx
                        .vendor
                        .find_buyback(item_spec)
                        .or_else(|| ctx.vendor.find_buyback(id_u32))
                    {
                        o.drag_source = Some((item.id, src_target));
                        o.thread.invoke(
                            "setDragger",
                            inventory_ui::PlayerInventory::dragger_args_for_item(&item),
                        );
                    } else {
                        o.drag_source = Some((id_u32, src_target));
                    }
                } else {
                    o.drag_source = Some((id_u32, src_target));
                }
            }
            ("cmdDragIconBegin", Some(src)) => {
                let target_enum = args
                    .get(1)
                    .and_then(|v| match v {
                        Value::Number(n) => Some(*n as u32),
                        _ => None,
                    })
                    .unwrap_or(0);
                let src_id = src as u32;
                o.drag_source = Some((src_id, target_enum));
                o.drag_begun_at = Some(std::time::Instant::now());
                // `Dragger.startDrag` (sprite 20646) waits for the host to invoke
                // `setDragger(iconType, ...updateArgs)` before setting `m_isDragging = true`.
                if target_enum == inventory_ui::CON_DRAGGER_INVENTORY {
                    if let Some(item) = inventory.find_bag(src_id) {
                        o.thread.invoke(
                            "setDragger",
                            inventory_ui::PlayerInventory::dragger_args_for_item(item),
                        );
                    }
                } else if target_enum == inventory_ui::CON_DRAGGER_PLAYER_EQUIPMENT {
                    if let Some(item) = inventory.find_equipped(src_id) {
                        o.thread.invoke(
                            "setDragger",
                            inventory_ui::PlayerInventory::dragger_args_for_item(item),
                        );
                    }
                } else if target_enum == flash_hud::hsl_enums::CON_DRAGGER_INVENTORY_QUEST {
                    // A MISSION ITEMS tab item (it can only be destroyed).
                    if let Some((item, _, _)) = super::destroy::mission_item(src_id) {
                        o.thread.invoke(
                            "setDragger",
                            inventory_ui::PlayerInventory::dragger_args_for_item(&item),
                        );
                    }
                } else if target_enum == flash_hud::hsl_enums::CON_DRAGGER_VENDOR_SALE {
                    if let Some(offer) = ctx.vendor.find_offer(src_id) {
                        o.thread.invoke(
                            "setDragger",
                            inventory_ui::PlayerInventory::dragger_args_for_item(&offer.item),
                        );
                    }
                } else if target_enum == flash_hud::hsl_enums::CON_DRAGGER_VENDOR_BUYBACK {
                    if let Some(item) = ctx.vendor.find_buyback(src_id) {
                        o.thread.invoke(
                            "setDragger",
                            inventory_ui::PlayerInventory::dragger_args_for_item(&item),
                        );
                    }
                } else if target_enum == inventory_ui::CON_DRAGGER_QUICKBAR
                    || target_enum == inventory_ui::CON_DRAGGER_ABILITY_PANEL
                {
                    let ability_id = if target_enum == inventory_ui::CON_DRAGGER_QUICKBAR {
                        game.bar
                            .get((src_id as usize).saturating_sub(1))
                            .map(|a| (a.0 as u32).max(1))
                    } else {
                        Some(src_id)
                    };
                    if let Some(ab_id) = ability_id {
                        o.thread.invoke(
                            "setDragger",
                            vec![
                                Value::Number(SLOT_ABILITY),
                                Value::Number(f64::from(ab_id)),
                                Value::Number(0.0),
                                Value::Bool(false),
                                Value::Number(f64::from(ab_id)),
                                Value::Number(0.0),
                                Value::Number(0.0),
                                Value::Number(0.0),
                                Value::Number(0.0),
                                Value::Number(1.0),
                                Value::Bool(false),
                                Value::Bool(false),
                                Value::Number(PLAYER_ID),
                            ],
                        );
                    }
                }
            }
            ("cmdDragIconEnd", Some(dst)) => {
                let dst_target = args
                    .get(1)
                    .and_then(|v| match v {
                        Value::Number(n) => Some(*n as u32),
                        _ => None,
                    })
                    .unwrap_or(0);
                let dst_id = dst as u32;
                let dst_slot = (dst as usize).saturating_sub(1);
                if let Some((src, src_target)) = o.drag_source.take() {
                    // The bag's drags start with the item's id.
                    let bag_src = (src_target == inventory_ui::CON_DRAGGER_INVENTORY)
                        .then(|| inventory.bag_slot_of(src))
                        .flatten()
                        .unwrap_or(src);
                    if src_target == flash_hud::hsl_enums::CON_DRAGGER_VENDOR_SALE
                        && dst_target == inventory_ui::CON_DRAGGER_INVENTORY
                    {
                        if let Some(ref mut t) = ctx.taxis {
                            let target_slot = if dst >= 1.0 { dst as i32 } else { -1 };
                            ctx.vendor.buy_offer(
                                src,
                                src,
                                target_slot,
                                inventory,
                                t,
                                &mut ctx.purse,
                                Some(&o.thread),
                                ctx.install.as_deref().map(|i| &*i.0),
                            );
                        }
                    } else if src_target == flash_hud::hsl_enums::CON_DRAGGER_VENDOR_BUYBACK
                        && dst_target == inventory_ui::CON_DRAGGER_INVENTORY
                    {
                        if let Some(ref mut t) = ctx.taxis {
                            let target_slot = if dst >= 1.0 { dst as i32 } else { -1 };
                            ctx.vendor.buyback_item(
                                src,
                                target_slot,
                                inventory,
                                t,
                                Some(&o.thread),
                                ctx.install.as_deref().map(|i| &*i.0),
                            );
                        }
                    } else if src_target == inventory_ui::CON_DRAGGER_INVENTORY
                        && dst_target == flash_hud::hsl_enums::CON_DRAGGER_VENDOR_SALE
                    {
                        if let Some(ref mut t) = ctx.taxis {
                            ctx.vendor.sell_bag_item(
                                src,
                                inventory,
                                t,
                                &mut ctx.purse,
                                Some(&o.thread),
                            );
                        }
                    } else if src_target == inventory_ui::CON_DRAGGER_INVENTORY
                        && dst_target == inventory_ui::CON_DRAGGER_INVENTORY
                    {
                        inventory.move_bag_to_bag(bag_src, dst_id);
                    } else if src_target == inventory_ui::CON_DRAGGER_INVENTORY
                        && dst_target == inventory_ui::CON_DRAGGER_PLAYER_EQUIPMENT
                    {
                        if let Some((name, why)) = inventory.refusal(bag_src) {
                            o.thread
                                .invoke("addChatMessage", inventory_ui::refusal_line(&name, why));
                        } else {
                            inventory.equip_from_bag(bag_src, dst_id);
                        }
                    } else if src_target == inventory_ui::CON_DRAGGER_PLAYER_EQUIPMENT
                        && dst_target == inventory_ui::CON_DRAGGER_INVENTORY
                    {
                        if !inventory.unequip_to_bag(src, dst_id)
                            && inventory.find_equipped(src).is_some()
                        {
                            // A full bag: SWTOR's line, and the gear stays on.
                            o.thread.invoke(
                                "addChatMessage",
                                vec![
                                    Value::Number(0.0),
                                    Value::Number(f64::from(0xFF6666u32)),
                                    Value::String(inventory_ui::inventory_full_text(None)),
                                ],
                            );
                        }
                    } else if dst_target == flash_hud::hsl_enums::CON_DRAGGER_PLAYER_OUTFIT {
                        // An item dropped on an outfit slot: its look is
                        // stamped there (`outfitter`).
                        let item = match src_target {
                            inventory_ui::CON_DRAGGER_INVENTORY => inventory.find_bag(src),
                            inventory_ui::CON_DRAGGER_PLAYER_EQUIPMENT => {
                                inventory.find_equipped(src)
                            }
                            _ => None,
                        };
                        if let Some(item) = item {
                            super::outfitter::queue_stamp(
                                dst_id,
                                item,
                                inventory.item_records.get(&item.id),
                            );
                        }
                    } else if dst_target == inventory_ui::CON_DRAGGER_DESTROY
                        || (dst_target == flash_hud::hsl_enums::CON_DRAGGER_NONE && dst < 0.0)
                    {
                        // Dropped outside every window (the dragger's
                        // `onMouseUpGameWorld` ends on index -1 and
                        // `CON_DRAGGER_NONE`): SWTOR asks first (`destroy`).
                        super::destroy::request(src_target, src, inventory);
                    } else if dst < 0.0 {
                        // Abilities and the rest dropped outside: nothing.
                    } else if src_target == inventory_ui::CON_DRAGGER_ABILITY_PANEL {
                        if let Some(idx) =
                            game.bar.iter().position(|a| ((a.0 as u32).max(1)) == src)
                            && dst_slot < game.bar.len()
                        {
                            game.bar[dst_slot] = game.bar[idx];
                            game.bar_layout.clone_from(&game.bar);
                        }
                    } else if src_target == inventory_ui::CON_DRAGGER_QUICKBAR || src_target == 0 {
                        let src_slot = (src as usize).saturating_sub(1);
                        if src_slot < game.bar.len()
                            && dst_slot < game.bar.len()
                            && src_slot != dst_slot
                        {
                            game.bar.swap(src_slot, dst_slot);
                            game.bar_layout.clone_from(&game.bar);
                        } else if let Some(idx) =
                            game.bar.iter().position(|a| ((a.0 as u32).max(1)) == src)
                            && dst_slot < game.bar.len()
                        {
                            game.bar[dst_slot] = game.bar[idx];
                            game.bar_layout.clone_from(&game.bar);
                        }
                    }
                }
                o.thread.invoke("setDragger", vec![Value::Null]);
            }
            ("cmdRegisterGameMouseInterest", _) => {
                o.game_mouse_interest = match args.first() {
                    Some(Value::Bool(b)) => *b,
                    Some(Value::Number(n)) => *n != 0.0,
                    _ => false,
                };
            }
            ("cmdDragIconClear", _) => {
                o.drag_source = None;
                o.thread.invoke("setDragger", vec![Value::Null]);
            }
            ("cmdUseItem", Some(id)) if o.loot_window_items.contains(&(id as u32)) => {
                o.loot_commands.push(("take".into(), Some(id as u32)));
            }
            ("cmdUseItem", Some(id))
                if vendor_use_route(&ctx.vendor, inventory, id as u32).is_some() =>
            {
                match vendor_use_route(&ctx.vendor, inventory, id as u32) {
                    Some(VendorUseRoute::Buyback(item_id)) => {
                        if let Some(ref mut t) = ctx.taxis {
                            ctx.vendor.buyback_item(
                                item_id,
                                -1,
                                inventory,
                                t,
                                Some(&o.thread),
                                ctx.install.as_deref().map(|i| &*i.0),
                            );
                        }
                    }
                    Some(VendorUseRoute::SellBag(item_id)) => {
                        if let Some(ref mut t) = ctx.taxis {
                            ctx.vendor.sell_bag_item(
                                item_id,
                                inventory,
                                t,
                                &mut ctx.purse,
                                Some(&o.thread),
                            );
                        }
                    }
                    None => {}
                }
            }
            ("cmdVendorBuyItem", Some(item_spec)) => {
                let unique_id = args.get(1).and_then(arg_u32).unwrap_or(0);
                let target_slot = args.get(2).and_then(arg_i32).unwrap_or(-1);
                if let Some(ref mut t) = ctx.taxis {
                    ctx.vendor.buy_offer(
                        item_spec as u32,
                        unique_id,
                        target_slot,
                        inventory,
                        t,
                        &mut ctx.purse,
                        Some(&o.thread),
                        ctx.install.as_deref().map(|i| &*i.0),
                    );
                }
            }
            ("cmdRequestVendorClose", _) => {
                ctx.vendor.close(&o.thread);
            }
            ("cmdRequestVendorSellJunk", _) => {
                if let Some(ref mut t) = ctx.taxis {
                    ctx.vendor
                        .sell_junk(inventory, t, &mut ctx.purse, Some(&o.thread));
                }
            }
            ("cmdRequestVendorRepairAll", _) => {
                if let Some(ref mut t) = ctx.taxis {
                    ctx.vendor.repair_all(inventory, t, Some(&o.thread));
                }
            }
            ("cmdVendorRepairItem", Some(item_spec)) => {
                if let Some(ref mut t) = ctx.taxis {
                    ctx.vendor
                        .repair_item(item_spec as u32, inventory, t, Some(&o.thread));
                }
            }
            ("cmdAcceptPendingReward", Some(mission_id)) => {
                let item_spec = args.get(1).and_then(arg_u32).unwrap_or(0);
                let missions = ctx.quest_index.as_deref_mut().and_then(|qi| qi.loaded());
                ctx.pending_rewards.accept_front(
                    mission_id as u32,
                    item_spec,
                    game,
                    inventory,
                    &mut ctx.purse,
                    missions,
                    ctx.install.as_deref().map(|i| &*i.0),
                    ctx.catalog.as_deref().map(|c| &*c.0),
                    Some(&o.thread),
                );
            }
            ("cmdNextPendingReward", _) => {
                ctx.pending_rewards.open_next(
                    &o.thread,
                    ctx.install.as_deref().map(|i| &*i.0),
                    ctx.catalog.as_deref().map(|c| &*c.0),
                );
            }
            ("cmdSetMissionRewardWindowVisible", _) => {
                let visible = match args.first() {
                    Some(Value::Bool(b)) => *b,
                    Some(Value::Number(n)) => *n != 0.0,
                    _ => false,
                };
                ctx.pending_rewards.set_visible(
                    visible,
                    &o.thread,
                    ctx.install.as_deref().map(|i| &*i.0),
                    ctx.catalog.as_deref().map(|c| &*c.0),
                );
            }
            ("cmdLootTakeAll", _) | ("cmdCloseLootWindow", _) => {
                o.loot_commands.push((name.clone(), None));
            }
            ("cmdGroupLootSelection", Some(item_id)) => {
                let choice = args.get(1).and_then(|v| match v {
                    Value::Number(n) => Some(*n as u32),
                    _ => None,
                });
                o.loot_commands.push((
                    format!("cmdGroupLootSelection:{}", choice.unwrap_or(0)),
                    Some(item_id as u32),
                ));
            }
            (command @ ("cmdUseItem" | USE_LINED_UP_ITEM), Some(id)) => {
                let lined_up = command == USE_LINED_UP_ITEM;
                let mut item_id = id as u32;
                if lined_up {
                    let Some(stack) = inventory.stack_like(item_id) else {
                        warn_player(o, "You have no more of that item.");
                        continue;
                    };
                    item_id = stack;
                } else if super::gifts::start(
                    &mut ctx.giving,
                    game,
                    inventory,
                    ctx.active_companion.as_deref(),
                    &o.alliance_contacts,
                    ctx.walk.as_deref(),
                    ctx.install.as_deref().map(|i| &*i.0),
                    ctx.catalog.as_deref().map(|c| &*c.0),
                    item_id,
                ) {
                    continue;
                }
                let player_level = game
                    .world
                    .unit(viewer::PLAYER)
                    .map_or(1, |u| u.level.max(1));
                let cap = game.area_level_cap.filter(|cap| *cap < game.player_level);
                if let Some(consumable) = inventory.peek_consumable(item_id, player_level, cap) {
                    // The fight stands still: it waits its turn, as an ability does.
                    if game.tactical.paused && !lined_up {
                        viewer_combat::tactical::press(game, play::queue::Press::Item(item_id));
                        continue;
                    }
                    match consumable {
                        inventory_ui::UseItemOutcome::ConsumedMedpac {
                            item_name,
                            ability_id,
                            spec,
                        } => match game.world.use_medpac(viewer::PLAYER, ability_id, spec) {
                            Ok(healed) => {
                                if !spec.reusable {
                                    inventory.consume_bag_item(item_id);
                                }
                                if healed > 0
                                    && let Some(me) = game.world.unit(viewer::PLAYER)
                                {
                                    let pos = crate::to_bevy(me.position) + Vec3::Y * 1.9;
                                    flytext.queue.spawn(
                                        format!("+{}", (healed / 100).max(1)),
                                        flash_hud::flytext::FlytextKind::Heal,
                                        [pos.x, pos.y, pos.z],
                                    );
                                }
                                o.thread.invoke(
                                    "addChatMessage",
                                    vec![
                                        Value::Number(0.0),
                                        Value::Number(f64::from(0x66FF88u32)),
                                        Value::String(format!("Used {item_name}.")),
                                    ],
                                );
                            }
                            Err(sim::Refusal::CombatLockout) => {
                                o.thread.invoke(
                                    "addChatMessage",
                                    vec![
                                        Value::Number(0.0),
                                        Value::Number(f64::from(0xFF4444u32)),
                                        Value::String(
                                            "You can only use one Medpac per fight.".into(),
                                        ),
                                    ],
                                );
                            }
                            Err(sim::Refusal::Cooling) => {
                                o.thread.invoke(
                                    "addChatMessage",
                                    vec![
                                        Value::Number(0.0),
                                        Value::Number(f64::from(0xFF4444u32)),
                                        Value::String("That Medpac is not ready yet.".into()),
                                    ],
                                );
                            }
                            Err(_) => {}
                        },
                        inventory_ui::UseItemOutcome::ConsumedStim {
                            item_name,
                            ability_id,
                            kind,
                            level,
                        } => {
                            let aura = sim::consumables::stim_aura(ability_id, kind, level);
                            if game.world.use_stim(viewer::PLAYER, aura).is_ok() {
                                inventory.consume_bag_item(item_id);
                                o.thread.invoke(
                                    "addChatMessage",
                                    vec![
                                        Value::Number(0.0),
                                        Value::Number(f64::from(0x66FF88u32)),
                                        Value::String(format!("Used {item_name}.")),
                                    ],
                                );
                            }
                        }
                        inventory_ui::UseItemOutcome::ConsumedAdrenal {
                            item_name,
                            ability_id,
                            kind,
                            level,
                        } => {
                            let aura = sim::consumables::adrenal_aura(ability_id, kind, level);
                            match game.world.use_adrenal(viewer::PLAYER, aura) {
                                Ok(()) => {
                                    inventory.consume_bag_item(item_id);
                                    o.thread.invoke(
                                        "addChatMessage",
                                        vec![
                                            Value::Number(0.0),
                                            Value::Number(f64::from(0x66FF88u32)),
                                            Value::String(format!("Used {item_name}.")),
                                        ],
                                    );
                                }
                                Err(sim::Refusal::CombatLockout) => {
                                    o.thread.invoke(
                                        "addChatMessage",
                                        vec![
                                            Value::Number(0.0),
                                            Value::Number(f64::from(0xFF4444u32)),
                                            Value::String(
                                                "You can only use one Adrenal per fight.".into(),
                                            ),
                                        ],
                                    );
                                }
                                Err(sim::Refusal::Cooling) => {
                                    o.thread.invoke(
                                        "addChatMessage",
                                        vec![
                                            Value::Number(0.0),
                                            Value::Number(f64::from(0xFF4444u32)),
                                            Value::String("That Adrenal is not ready yet.".into()),
                                        ],
                                    );
                                }
                                Err(_) => {}
                            }
                        }
                        _ => {}
                    }
                } else if !lined_up {
                    match inventory.use_item_by_id(item_id) {
                        inventory_ui::UseItemOutcome::Equipped { item_name, .. } => {
                            o.thread.invoke(
                                "addChatMessage",
                                vec![
                                    Value::Number(0.0),
                                    Value::Number(f64::from(0x66CCFFu32)),
                                    Value::String(format!("Equipped {item_name}.")),
                                ],
                            );
                        }
                        inventory_ui::UseItemOutcome::Unequipped { item_name, .. } => {
                            o.thread.invoke(
                                "addChatMessage",
                                vec![
                                    Value::Number(0.0),
                                    Value::Number(f64::from(0x66CCFFu32)),
                                    Value::String(format!("Unequipped {item_name}.")),
                                ],
                            );
                        }
                        inventory_ui::UseItemOutcome::CannotEquip { item_name, why } => {
                            let line = inventory_ui::refusal_line(&item_name, why);
                            o.thread.invoke("addChatMessage", line);
                        }
                        inventory_ui::UseItemOutcome::BagFull => {
                            // SWTOR's line; the gear stays on.
                            o.thread.invoke(
                                "addChatMessage",
                                vec![
                                    Value::Number(0.0),
                                    Value::Number(f64::from(0xFF6666u32)),
                                    Value::String(inventory_ui::inventory_full_text(None)),
                                ],
                            );
                        }
                        inventory_ui::UseItemOutcome::NoUse { item_name } => {
                            info!(
                                "inventory: {item_name} has no use in the game yet (mounts, pets, emotes...)"
                            );
                        }
                        inventory_ui::UseItemOutcome::None
                        | inventory_ui::UseItemOutcome::ConsumedMedpac { .. }
                        | inventory_ui::UseItemOutcome::ConsumedStim { .. }
                        | inventory_ui::UseItemOutcome::ConsumedAdrenal { .. } => {}
                    }
                }
            }
            ("cmdSocialHideHelmet", _) => {
                let is_player = match args.first() {
                    Some(Value::Bool(b)) => *b,
                    _ => true,
                };
                if is_player {
                    let hide = match args.get(1) {
                        Some(Value::Bool(b)) => *b,
                        Some(Value::Number(n)) => *n != 0.0,
                        _ => !inventory.hide_helmet,
                    };
                    inventory.hide_helmet = hide;
                    inventory.dirty = true;
                }
            }
            ("cmdUnifyAppearanceToChest", _) => {
                let is_player = match args.first() {
                    Some(Value::Bool(b)) => *b,
                    _ => true,
                };
                if is_player {
                    inventory.unify_colors = !inventory.unify_colors;
                    inventory.dirty = true;
                }
            }
            ("cmdSetPlayerDarkSideCorruptionVisibility", _) => {
                let show = match args.first() {
                    Some(Value::Bool(b)) => *b,
                    Some(Value::Number(n)) => *n != 0.0,
                    _ => !inventory.dark_side_corruption,
                };
                inventory.dark_side_corruption = show;
                inventory.dirty = true;
            }
            ("cmdActivateEquipment", _) => {
                inventory.dirty = true;
            }
            (
                "cmdSelectDiscipline"
                | "cmdCommitDiscipline"
                | "cmdCommitAdvancedClass"
                | "cmdLoadPlayerLoadout"
                | "cmdsSetDisciplineChoice"
                | "cmdCommitDisciplineUtilities"
                | "cmdResetDisciplineUtilities",
                _,
            ) if kit_locked(game).is_some() => {
                if let Some(why) = kit_locked(game) {
                    warn_player(o, why);
                }
            }
            ("cmdSelectDiscipline" | "cmdCommitDiscipline", Some(n)) => {
                // The Combat Styles tab passes the discipline's record id;
                // an older caller passes its 1-based place within the
                // active combat style's three disciplines.
                let resolved = (n.is_finite() && n >= 1.0)
                    .then(|| {
                        let (inst, cat) = (ctx.install.as_deref()?, ctx.catalog.as_deref()?);
                        super::discipline::resolve_discipline_id(&inst.0, &cat.0, n as u64)
                    })
                    .flatten()
                    .map(|(li, di, _)| (li, di))
                    .or_else(|| {
                        let gameplay = &game.menu.gameplay;
                        let di = super::discipline::discipline_index_in_style(
                            gameplay.loadout,
                            gameplay.chosen().advanced,
                            n as usize,
                        )?;
                        Some((gameplay.loadout, di))
                    });
                if let Some(kit) = resolved {
                    choose_kit(commands, o, game, inventory, kit, false);
                }
            }
            ("cmdCommitAdvancedClass", Some(n)) => {
                if n >= 1.0
                    && let (Some(inst), Some(cat)) =
                        (ctx.install.as_deref(), ctx.catalog.as_deref())
                    && let Some((li, di, _)) =
                        super::discipline::resolve_advanced_class_id(&inst.0, &cat.0, n as u64)
                {
                    choose_kit(commands, o, game, inventory, (li, di), true);
                }
            }
            ("cmdToggleCombatStylesIconsWindow", _) => {}
            ("cmdRequestUpdateCombatStylesIcons", _) => {
                o.last_discipline = None;
            }
            ("cmdCreatePlayerLoadout", _) => {
                let name = match args.first() {
                    Some(Value::String(s)) => Some(s.as_str()),
                    _ => None,
                };
                if crate::charselect::create_player_loadout(game, name, inventory.worn_gear())
                    .is_some()
                {
                    crate::charselect::save_loadouts(game);
                    inventory.dirty = true;
                }
            }
            ("cmdCopyActivePlayerLoadout", Some(slot)) => {
                if crate::charselect::copy_active_to_loadout(
                    game,
                    slot.max(0.0) as u8,
                    inventory.worn_gear(),
                ) {
                    crate::charselect::save_loadouts(game);
                    inventory.dirty = true;
                }
            }
            ("cmdLoadPlayerLoadout", Some(slot)) => {
                if let Some(kit) = crate::charselect::switch_to_loadout(
                    game,
                    slot.max(0.0) as u8,
                    inventory.worn_gear(),
                ) {
                    put_on(commands, o, game, inventory, &kit);
                }
            }
            ("cmdSetPlayerLoadoutName", Some(slot)) => {
                if let Some(Value::String(name)) = args.get(1)
                    && crate::charselect::rename_loadout(game, slot.max(0.0) as u8, name)
                {
                    crate::charselect::save_loadouts(game);
                    inventory.dirty = true;
                }
            }
            // Galactic Starfighter hangar loadout commands in `ui_hud.dis` (`m_shipDragger`).
            (
                "cmdCreateNewLoadout"
                | "cmdLoadLoadout"
                | "cmdSetReadyLoadout"
                | "cmdRequestRemoveReadyLoadout"
                | "cmdRequestSwapReadyLoadout",
                _,
            ) => {}
            // The Ability Tree: one utility choice picked at an unlock tier.
            // The movie passes the chosen ability's id and its level.
            ("cmdsSetDisciplineChoice", Some(asset)) => {
                let level = args.get(1).and_then(|v| match v {
                    Value::Number(n) => Some(*n as i64),
                    Value::String(s) => s.parse::<i64>().ok(),
                    _ => None,
                });
                if let (Some(level), Some(inst), Some(cat)) =
                    (level, ctx.install.as_deref(), ctx.catalog.as_deref())
                {
                    let chosen = game.menu.gameplay.chosen();
                    if let Some((tier, slot)) = super::discipline::choice_slot(
                        &inst.0,
                        &cat.0,
                        chosen.advanced,
                        chosen.key,
                        asset.max(0.0) as u64,
                        level,
                    ) {
                        game.menu.gameplay.set_utility_slot(tier, slot);
                        commands.insert_resource(crate::LoadoutRequest);
                    }
                }
            }
            ("cmdCommitDisciplineUtilities", _) => {
                commands.insert_resource(crate::LoadoutRequest);
            }
            ("cmdResetDisciplineUtilities", _) => {
                game.menu.gameplay.reset_utilities();
                commands.insert_resource(crate::LoadoutRequest);
            }
            // Both abandon commands take no arguments in the movie's shared
            // wrapper. No dumped movie calls them. OpenHero keeps one combat
            // style whose discipline is always chosen, so there is nothing
            // to abandon and the choice stays as it is.
            ("cmdRequestAbandonDiscipline" | "cmdRequestAbandonDisciplineInTheField", _) => {}
            // The window's answer for a combat style is read with its own
            // getter, which the host sets from the play settings.
            ("cmdSendDisciplineUtilityInfo", _) => {}
            ("cmdSendChat", _) => {
                if let Some(Value::String(msg)) = args.first()
                    && !msg.trim().is_empty()
                {
                    o.thread.invoke(
                        "addChatMessage",
                        vec![
                            Value::Number(0.0),
                            Value::Number(f64::from(0xFFFFFFu32)),
                            Value::String(format!("You: {}", msg.trim())),
                        ],
                    );
                }
            }
            ("cmdAbandonQuest", Some(qid)) => {
                let target_id = qid as u32;
                if let Some(id) = held_mission(&game.world.quests, target_id) {
                    let index = ctx.quest_index.as_deref();
                    let mission = index.and_then(|i| i.missions.as_ref()?.get(id));
                    info!(
                        "missions: the player gave up {} at step {:?}",
                        mission.map_or("?", |m| m.label()),
                        game.world.quests.step(id)
                    );
                    abandon_mission(game, id);
                    o.untracked_quests.remove(&target_id);
                    crate::ui_sound::request("play_gui_interface_questabandoned");
                }
            }
            ("cmdResetQuest", Some(qid)) => {
                let target_id = qid as u32;
                let full_id = held_mission(&game.world.quests, target_id);
                // Back to the step the mission was handed out at, with no
                // task done; its empty first step would show no task. A
                // flashpoint the player is in is built again from its start,
                // so the area agrees with the mission.
                if let Some(id) = full_id {
                    commands.queue(move |world: &mut World| {
                        world.resource_scope(|world, mut index: Mut<crate::QuestIndex>| {
                            let Some(missions) = index.missions() else {
                                return;
                            };
                            let here = world
                                .get_resource::<viewer::AreaPlay>()
                                .map(|a| a.id.clone());
                            let Some(mut game) = world.get_resource_mut::<crate::Game>() else {
                                return;
                            };
                            // Left first, or leaving it later would undo the
                            // reset.
                            if game.talk.is_some() {
                                game.close_talk(true);
                            }
                            let mut log = game.world.quests.clone();
                            let own_area = missions.reset(&mut log, id);
                            let rebuild = here
                                .filter(|area| own_area.is_some() && area.parse().ok() == own_area);
                            if rebuild.is_some() && game.defeat.is_some() {
                                game.log.push(
                                    "Revive before starting the flashpoint over.".to_string(),
                                );
                                return;
                            }
                            let old = std::mem::replace(&mut game.world.quests, log);
                            let taken_out: Vec<u64> = old
                                .iter()
                                .map(|(q, _)| q)
                                .filter(|q| game.world.quests.progress(*q).is_none())
                                .collect();
                            crate::story::save_quests(&mut game);
                            if let Some(area) = rebuild {
                                game.log.push("Starting the flashpoint over.".to_string());
                                game.cut_talk();
                                crate::area_exits::ask_trip(crate::area_exits::Trip {
                                    area,
                                    path: None,
                                });
                            }
                            index.started_over.extend(taken_out);
                        });
                    });
                }
            }
            ("cmdTrackQuest", Some(qid)) => {
                let target_id = qid as u32;
                let tracked = args
                    .get(1)
                    .and_then(|v| match v {
                        Value::Bool(b) => Some(*b),
                        _ => None,
                    })
                    .unwrap_or(true);
                if tracked {
                    o.untracked_quests.remove(&target_id);
                } else {
                    o.untracked_quests.insert(target_id);
                }
            }
            ("cmdSetOptionValue" | "cmdOptionPreChangeCallback", _) => {
                let id = match args.first() {
                    Some(Value::String(s)) => s.as_str(),
                    _ => "",
                };
                let val_buf: String;
                let val = match args.get(1) {
                    Some(Value::String(s)) => s.as_str(),
                    Some(Value::Number(n)) => {
                        val_buf = n.to_string();
                        val_buf.as_str()
                    }
                    Some(Value::Bool(b)) => {
                        if *b {
                            "true"
                        } else {
                            "false"
                        }
                    }
                    _ => "",
                };
                match id {
                    "openhero_hud_layout" => {
                        o.thread.load_preset(val.to_string());
                    }
                    "openhero_hud_scale" => {
                        if let Ok(s) = val.parse::<f64>() {
                            game.menu.hud_scale = s as f32;
                            o.thread.set_scale(s);
                            crate::save_hud_scale(game.menu.hud_scale);
                            o.thread
                                .set_window_sizes(super::size_bar::movie_sizes(&game.menu));
                        }
                    }
                    "GUI_MiniMapZoom" => {
                        if let Ok(z) = val.trim().parse::<f32>()
                            && z.is_finite()
                        {
                            let clamped = z.clamp(0.25, 4.0);
                            if (o.minimap_zoom - clamped).abs() > f32::EPSILON {
                                o.minimap_zoom = clamped;
                                o.last_minimap = None;
                            }
                        }
                    }
                    "openhero_god_mode" => {
                        let on = val == "true" || val == "1";
                        game.menu.gameplay.god_mode = on;
                        if let Some(me) =
                            game.world.units.iter_mut().find(|u| u.id == viewer::PLAYER)
                        {
                            me.god_mode = on;
                            if on {
                                me.hp = me.max_hp;
                            }
                        }
                    }
                    "openhero_autoplay" => {
                        let on = val == "true" || val == "1";
                        game.menu.gameplay.autoplay = on;
                        if !on {
                            game.movement = (0.0, 0.0);
                        }
                    }
                    "openhero_unlock_all_appearances" => {
                        game.menu.gameplay.unlock_all_appearances = val == "true" || val == "1";
                        crate::config::save_gameplay(game);
                    }
                    "openhero_require_class_trainer" => {
                        crate::config::set_require_class_trainer(val == "true" || val == "1");
                    }
                    "openhero_cloth_physics" => {
                        game.menu.gameplay.cloth_physics = val == "true" || val == "1";
                    }
                    "openhero_np_show_self" => {
                        game.menu.gameplay.nameplate_show_self = val == "true" || val == "1";
                        crate::config::save_gameplay(game);
                    }
                    "openhero_np_show_friendly_npcs" => {
                        game.menu.gameplay.nameplate_show_friendly_npcs =
                            val == "true" || val == "1";
                        crate::config::save_gameplay(game);
                    }
                    "openhero_np_show_enemy_npcs" => {
                        game.menu.gameplay.nameplate_show_enemy_npcs = val == "true" || val == "1";
                        crate::config::save_gameplay(game);
                    }
                    "openhero_np_show_companion" => {
                        game.menu.gameplay.nameplate_show_companion = val == "true" || val == "1";
                        crate::config::save_gameplay(game);
                    }
                    "openhero_np_always_show" => {
                        game.menu.gameplay.nameplate_always_show = val == "true" || val == "1";
                        crate::config::save_gameplay(game);
                    }
                    "openhero_np_scale_distance" => {
                        game.menu.gameplay.nameplate_scale_with_distance =
                            val == "true" || val == "1";
                        crate::config::save_gameplay(game);
                    }
                    "openhero_np_friendly_health" => {
                        game.menu.gameplay.nameplate_friendly_health_bar =
                            val == "true" || val == "1";
                        crate::config::save_gameplay(game);
                    }
                    "openhero_np_enemy_health" => {
                        game.menu.gameplay.nameplate_enemy_health_bar = val == "true" || val == "1";
                        crate::config::save_gameplay(game);
                    }
                    "openhero_np_health_only_damaged" => {
                        game.menu.gameplay.nameplate_health_only_damaged =
                            val == "true" || val == "1";
                        crate::config::save_gameplay(game);
                    }
                    "openhero_sim_pop" => {
                        let on = val == "true" || val == "1";
                        game.menu.gameplay.sim_pop = if on { 2 } else { 0 };
                        crate::config::save_gameplay(game);
                    }
                    "openhero_perf_overlay" => {
                        game.menu.gameplay.graphics.show_perf_overlay = val == "true" || val == "1";
                        crate::config::save_gameplay(game);
                    }
                    id if id.starts_with("openhero_")
                        && super::graphics_opts::is_graphics_option(id) =>
                    {
                        super::graphics_opts::apply(game, &mut ctx.display, id, val);
                    }
                    "openhero_combat_style" => {
                        let style = input::options::CombatStyle::from_name(val);
                        crate::set_style(game, style, true);
                    }
                    "openhero_action_preset" => {
                        let preset = super::preferences_ui::ACTION_PRESETS
                            .into_iter()
                            .find(|p| p.name().eq_ignore_ascii_case(val.trim()));
                        if let Some(preset) = preset {
                            game.menu.gameplay.set_action_preset(preset);
                            crate::config::apply_action_rules(game);
                            crate::config::save_gameplay(game);
                        }
                    }
                    // One extra combat rule, such as `openhero_action_dodge`.
                    id if action_rule_of(id).is_some() => {
                        if let Some(rule) = action_rule_of(id) {
                            let on = val == "true" || val == "1";
                            game.menu.gameplay.set_action_rule(rule, on);
                            crate::config::apply_action_rules(game);
                            crate::config::save_gameplay(game);
                        }
                    }
                    "openhero_action_ground_on_target" => {
                        game.menu.gameplay.action_ground_on_target = val == "true" || val == "1";
                        crate::config::save_gameplay(game);
                    }
                    "openhero_ability_wheel" => {
                        game.menu.gameplay.ability_wheel = val == "true" || val == "1";
                        crate::config::add_wheel_keys(game);
                        crate::config::save_gameplay(game);
                    }
                    "openhero_ability_wheel_slow" => {
                        game.menu.gameplay.ability_wheel_slow = val == "true" || val == "1";
                        crate::config::save_gameplay(game);
                    }
                    "openhero_action_shoulder_offset" => {
                        if let Ok(v) = val.parse::<f32>() {
                            game.menu.gameplay.action_shoulder_offset = v.clamp(-1.0, 1.0);
                            crate::config::save_gameplay(game);
                        }
                    }
                    "openhero_action_vertical_offset" => {
                        if let Ok(v) = val.parse::<f32>() {
                            game.menu.gameplay.action_vertical_offset = v.clamp(-0.5, 0.75);
                            crate::config::save_gameplay(game);
                        }
                    }
                    "openhero_action_shoulder_left" => {
                        game.menu.gameplay.action_shoulder_left = val == "true" || val == "1";
                        crate::config::save_gameplay(game);
                    }
                    "openhero_action_dynamic_fov" => {
                        game.menu.gameplay.action_dynamic_fov = val == "true" || val == "1";
                        crate::config::save_gameplay(game);
                    }
                    "openhero_action_free_orbit_ooc" => {
                        game.menu.gameplay.action_free_orbit_ooc = val == "true" || val == "1";
                        crate::config::save_gameplay(game);
                    }
                    "openhero_quick_cast_ground" => {
                        game.menu.gameplay.quick_cast_ground =
                            match val.trim().to_ascii_lowercase().as_str() {
                                "automatic" | "auto" | "1" => {
                                    input::options::QuickCastGround::Automatic
                                }
                                "on" | "instant" | "2" => input::options::QuickCastGround::On,
                                _ => input::options::QuickCastGround::Off,
                            };
                        crate::config::save_gameplay(game);
                    }
                    "openhero_action_double_tap_dodge" => {
                        game.menu.gameplay.action_double_tap_dodge = val == "true" || val == "1";
                        crate::config::save_gameplay(game);
                    }
                    "openhero_action_hold_repeat_light" => {
                        game.menu.gameplay.action_hold_repeat_light = val == "true" || val == "1";
                        crate::config::save_gameplay(game);
                    }
                    "openhero_action_bar_style" => {
                        game.menu.gameplay.action_bar_style =
                            match val.trim().to_ascii_lowercase().as_str() {
                                "eso" | "esodual5plus1" | "eso_dual_5_plus_1" | "dual" | "1" => {
                                    input::options::ActionBarStyle::EsoDual5Plus1
                                }
                                _ => input::options::ActionBarStyle::FullSwtor,
                            };
                        crate::config::save_gameplay(game);
                    }
                    "openhero_action_reticle_opacity" => {
                        if let Ok(v) = val.parse::<f32>() {
                            game.menu.gameplay.action_reticle_opacity = v.clamp(0.1, 1.0);
                            crate::config::save_gameplay(game);
                        }
                    }
                    "openhero_action_interact_prompt" => {
                        game.menu.gameplay.action_interact_prompt = val == "true" || val == "1";
                        crate::config::save_gameplay(game);
                    }
                    "openhero_action_interact_covers" => {
                        game.menu.gameplay.action_interact_covers = val == "true" || val == "1";
                        crate::config::save_gameplay(game);
                    }
                    "openhero_action_minimal_hud" => {
                        game.menu.gameplay.action_minimal_hud = val == "true" || val == "1";
                        crate::config::save_gameplay(game);
                    }
                    "openhero_action_top_compass" => {
                        game.menu.gameplay.action_top_compass = val == "true" || val == "1";
                        crate::config::save_gameplay(game);
                    }
                    "openhero_loadout" | "openhero_discipline" if kit_locked(game).is_some() => {
                        if let Some(why) = kit_locked(game) {
                            warn_player(o, why);
                        }
                    }
                    "openhero_loadout" => {
                        if let Some(li) = input::options::LOADOUTS
                            .iter()
                            .position(|(_, name)| *name == val)
                        {
                            choose_kit(commands, o, game, inventory, (li, 0), false);
                        }
                    }
                    "openhero_discipline" => {
                        let named = |li: usize, d: &input::options::Discipline| {
                            let class = input::options::LOADOUTS[li].1;
                            format!("{class}: {} ({})", d.name, d.advanced_name) == val
                        };
                        let kit = input::options::DISCIPLINES.iter().enumerate().find_map(
                            |(li, list)| Some((li, list.iter().position(|d| named(li, d))?)),
                        );
                        if let Some(kit) = kit {
                            choose_kit(commands, o, game, inventory, kit, false);
                        }
                    }
                    "openhero_player_model" => {
                        if let Some(idx) = game.menu.players.iter().position(|m| m == val) {
                            game.menu.player = idx;
                            commands.insert_resource(crate::PlayerModelRequest);
                        }
                    }
                    "openhero_char_creator" => {
                        super::preferences_ui::close(o, game);
                        commands.insert_resource(crate::creator::CreatorRequest);
                    }
                    "openhero_spawn_enemy" => {
                        super::preferences_ui::close(o, game);
                        super::custom_menus::open_builtin_menu(o, super::custom_menus::SPAWNER_ID);
                        commands.insert_resource(crate::spawner::OpenRequest);
                    }
                    "openhero_remove_enemies" => {
                        commands.insert_resource(crate::spawner::RemoveRequest);
                    }
                    "openhero_map_picker" => {
                        super::preferences_ui::close(o, game);
                        super::custom_menus::open_builtin_menu(o, super::custom_menus::TRAVEL_ID);
                        commands.insert_resource(crate::area_stream::OpenPickerRequest);
                    }
                    "openhero_test_area" => {
                        super::preferences_ui::close(o, game);
                        commands.insert_resource(crate::TestAreaRequest);
                    }
                    "openhero_story_class" => {
                        if let Some(class) = crate::story::class_of_label(val) {
                            super::preferences_ui::close(o, game);
                            commands.insert_resource(crate::story::StoryTestRequest(class));
                        }
                    }
                    "OpenHero_Testing_GrantStarterCompanion" => {
                        grant_starter_companion(o, game, ctx);
                    }
                    id if crate::flashpoint_test::Request::of(id).is_some() => {
                        if let Some(request) =
                            crate::flashpoint_test::Request::of_option(&name, id, val)
                        {
                            super::preferences_ui::close(o, game);
                            commands.queue(move |world: &mut World| request.run(world));
                        }
                    }
                    "openhero_reset_controls" => {
                        let (kb, pad) = input::options::defaults(game.style);
                        game.mapper.profiles[input::options::KEYBOARD] = kb;
                        game.mapper.profiles[input::options::PAD] = pad;
                        crate::save_profiles(game);
                    }
                    "openhero_mouse_speed" => {
                        if let Ok(v) = val.parse::<f32>() {
                            game.mapper.profiles[input::options::KEYBOARD].mouse_speed =
                                v.clamp(0.1, 5.0);
                        }
                    }
                    "openhero_stick_speed" => {
                        if let Ok(v) = val.parse::<f32>() {
                            game.mapper.profiles[input::options::PAD].look_speed =
                                v.clamp(0.5, 8.0);
                        }
                    }
                    "openhero_dead_zone" => {
                        if let Ok(v) = val.parse::<f32>() {
                            game.mapper.profiles[input::options::PAD].dead_zone = v.clamp(0.0, 0.5);
                        }
                    }
                    "openhero_invert_y" => {
                        let on = val == "true" || val == "1";
                        for p in &mut game.mapper.profiles {
                            p.invert_y = on;
                        }
                    }
                    "openhero_subtitles_above" => {
                        game.menu.subtitle.above = val == "true" || val == "1";
                    }
                    "openhero_subtitle_size" => {
                        if let Ok(v) = val.parse::<f32>() {
                            game.menu.subtitle.scale = v.clamp(0.8, 1.6);
                        }
                    }
                    "openhero_subtitle_bg" => {
                        if let Ok(v) = val.parse::<f32>() {
                            game.menu.subtitle.background = v.clamp(0.0, 0.8);
                        }
                    }
                    "openhero_speaker_colour" => {
                        if let Some(idx) = input::options::SPEAKER_COLOURS
                            .iter()
                            .position(|(name, _)| *name == val)
                        {
                            game.menu.subtitle.speaker = idx;
                        }
                    }
                    "openhero_cnv_sharpen" => {
                        game.menu.subtitle.conversation_sharpen = val == "true" || val == "1";
                    }
                    "openhero_char_upscale" => {
                        game.menu.subtitle.character_upscale_2x = val == "true" || val == "1";
                    }
                    "openhero_skin_normal_strength" => {
                        if let Some(idx) = input::options::SKIN_NORMAL_STRENGTH
                            .iter()
                            .position(|(name, _)| *name == val)
                        {
                            game.menu.subtitle.skin_normal_strength = idx;
                        }
                    }
                    "FlyText_Enabled" => {
                        flytext.enabled = val == "true" || val == "1";
                    }
                    "FlyText_Scale" => {
                        if let Ok(v) = val.parse::<f32>() {
                            flytext.scale = v.clamp(0.5, 2.0);
                        }
                    }
                    _ => {
                        if !flash_hud::options::route_option_command(&name, &args) {
                            debug!("SWTOR HUD option {id} = {val}");
                        }
                    }
                }
            }
            ("OnCancelChangeOptionValues", _) => {
                super::preferences_ui::close(o, game);
            }
            ("cmdToggleLayoutWindow", _) => {
                o.layout_editor_open = !o.layout_editor_open;
                super::tactical_layout::sync(o);
                o.thread.invoke(
                    "asInvokeOnToggleEditMode",
                    vec![Value::Bool(o.layout_editor_open)],
                );
            }
            ("cmdRevivePlayer", _) => {
                // A revive window button: the ability it names.
                if let Some(Value::String(ability)) = args.first()
                    && let Some(choice) = super::death_window::choice(ability)
                {
                    game.revive_choice = Some(choice);
                }
            }
            ("cmdAnswerCall", _) => {
                // The holocom button: the call's mission (the id it was
                // sent with) and its conversation type.
                if let Some(Value::Number(mission)) = args.first()
                    && *mission >= 0.0
                {
                    o.answer_call = Some(*mission as usize);
                }
            }
            ("cmdEditWindowClosed", _) => {
                o.layout_editor_open = false;
            }
            ("cmdOpenHeroPanelClosed", _) => {
                let key = match args.first() {
                    Some(Value::String(s)) => s.to_ascii_lowercase(),
                    _ => String::new(),
                };
                let toggle = closed_window_toggle(&key);
                match toggle {
                    // SWTOR's own movies for these stay closed: the windows
                    // are `sheet_ui`'s and `game_windows`'.
                    Some("char_sheet" | "inventory" | "abilities") => {}
                    Some("mission_log") => o.mission_log_open = false,
                    Some("ship") => o.ship_open = false,
                    Some("crew_skills") => o.crew_skills_open = false,
                    Some("prefs") => {
                        super::preferences_ui::close(o, game);
                    }
                    Some("map") => o.map_open = false,
                    Some("layout") => o.layout_editor_open = false,
                    _ => {
                        if !o.windows.close_by_alias(&key) && !key.is_empty() {
                            debug!("SWTOR HUD closed window {key}, which has no host toggle");
                        }
                    }
                }
                if let Some(event) = toggle.and_then(closed_event) {
                    o.thread.invoke(event, vec![Value::Bool(false)]);
                }
            }
            // Both the world map window and the always-on area map overlay
            // (`HudWorldMap`, which sends it as soon as it is enabled, at
            // every load) say "opened", with nothing to tell them apart, so
            // the window counts as open only when we opened it
            // (`showWorldMap`, from M or the menu bar). Its own close button
            // does tell us when it shuts.
            // The window's panels are ready once it opens: the area's one
            // instance again, so the World Map hides its instance drop-down
            // (status 2 is `AIS_OPEN`).
            ("cmdOnWorldMapOpened", _) => {
                o.thread.invoke(
                    "setInstanceTravelData",
                    vec![Value::Number(1.0), Value::Number(1.0), Value::Number(2.0)],
                );
            }
            ("cmdOnWorldMapClosed", _) => {
                o.map_open = false;
                o.world_map_page = None;
            }
            ("cmdShowMapLink", Some(note_id)) => {
                let target_note_id = note_id as u32;
                let cur_area = o.last_map_info.area_id.parse::<u64>().ok();
                if let Some(cached) = o.area_map.as_ref()
                    && let Some(note) = cached
                        .notes
                        .iter()
                        .find(|n| super::map_markers::note_id(n.id) == target_note_id)
                    && note.link_area.is_none_or(|a| cur_area == Some(a))
                    && let Some(target_map) = note.link_map
                    && let Some(target_idx) = cached.maps.page_index_by_id(target_map)
                {
                    o.world_map_page = Some(target_idx);
                }
            }
            ("cmdSetCrewSkillsWindowEnabled", _) => {
                if let Some(Value::Bool(b)) = args.first() {
                    o.crew_skills_open = *b;
                }
            }
            ("cmdToggleCharacterSheetWindow", _) => {
                super::sheet_ui::toggle(o, super::sheet_ui::Which::Character);
            }
            ("cmdToggleDisciplinesWindow", _) => super::sheet_ui::toggle_styles(o),
            ("cmdRequestInventorySort", Some(order)) => {
                inventory.sort_bag(order.max(0.0) as u32);
            }
            ("cmdToggleAbilitiesWindow", _) => {
                super::game_windows::toggle(o, super::game_windows::Win::Abilities);
            }
            ("cmdInventoryWindowOpened", _) => {
                super::sheet_ui::set_open(o, super::sheet_ui::Which::Inventory, true);
            }
            // SWTOR's own bag movie says this as it unloads.
            ("cmdInventoryWindowClosed", _) => {}
            ("cmdToggleShipSheet", _) => {
                o.ship_open = !o.ship_open;
                o.thread
                    .invoke("onChangedShipSheetEnabled", vec![Value::Bool(o.ship_open)]);
            }
            ("cmdToggleCrewSkillsWindow", _) => {
                o.crew_skills_open = !o.crew_skills_open;
                o.thread.invoke(
                    "onChangedGuiCrewSkillsEnabled",
                    vec![Value::Bool(o.crew_skills_open)],
                );
            }
            ("cmdConversationChoiceRequest" | "cmdCommitConversationRequest", _) => {
                let choice_idx = args.get(1).and_then(|v| match v {
                    Value::Number(n) => Some(*n as usize),
                    _ => None,
                });
                // The node the wheel was shown for: a request for another
                // (one sent before the walk moved on) picks nothing.
                let node = match args.first() {
                    Some(Value::Number(n)) => Some(*n as i64),
                    _ => None,
                };
                if let (Some(t), Some(idx)) = (game.talk.as_mut(), choice_idx)
                    && idx >= 1
                    && node.is_none_or(|n| t.walk.at == Some(n))
                    && t.walk.pick_for(&t.class, t.female, idx - 1)
                {
                    t.walk.skip_silent_routing(&t.class, t.female);
                    t.selected = 0;
                    t.stop_voice = true;
                }
            }
            // The movie sends this for the skip key the host forwards to it
            // (`onConvoSkip`, after the host's own conversation keys took
            // the press): skipping here too moved on a second line, so
            // the player's reply after a skipped line was never heard.
            ("cmdConversationSkip", _) => {}
            // The taxi window: a terminal clicked, and the window closed.
            ("cmdTakeTaxiRoute", Some(n)) if n >= 1.0 => crate::taxi::pick(n as u32),
            ("hideTaxiMap", _) => crate::taxi::close(),
            // Quick Travel: bind point selected from QuickTravelWindow / QuickTravelList.
            ("cmdSelectQuickTravelLocation", _) => {
                let id = match args.get(2).or_else(|| args.get(1)) {
                    Some(Value::Number(n)) if *n > 0.0 => Some(*n as u64),
                    Some(Value::String(s)) => s.trim().parse::<u64>().ok(),
                    _ => None,
                };
                if let Some(bind_id) = id {
                    crate::travel::select(bind_id);
                }
            }
            // The elevator window: a floor clicked (its number, from 1),
            // and the window closed.
            ("cmdElevatorGoToFloor", Some(n)) if n >= 1.0 => crate::elevators::pick(n as u32),
            ("cmdElevatorBoardWindowClosed", _) => crate::elevators::close(),
            // A window of the movie's own opened (1) or closed (2). The first
            // number says which window.
            ("cmdWindowStatusCallback", _) => {
                let number = |i: usize| match args.get(i) {
                    Some(Value::Number(n)) => *n as i64,
                    _ => 0,
                };
                let open = number(1) == 1;
                match number(0) {
                    // Character select's button opens the host's window
                    // itself, and the movie's stays shut there.
                    2 if crate::charselect::active() => {}
                    2 => super::preferences_ui::set_open(o, game, open),
                    // The warzone invitation. `HudThread::movie_windows`
                    // follows the movie's other windows and its dialogs.
                    9 => o.windows.warzone_invite = open,
                    _ => {}
                }
            }
            // The Escape menu's Quit Game and Exit to Main Menu, and the same
            // buttons of the movie's own game options. Both ask first.
            ("cmdQuitGame", _) => exit_prompt::ask(o, commands, Question::ToDesktop),
            ("cmdLogout", _) => exit_prompt::ask(o, commands, Question::ToMenu),
            (exit_prompt::CONFIRM_DESKTOP, _) => {
                exit_prompt::answer(o, commands, Some(Question::ToDesktop));
            }
            (exit_prompt::CONFIRM_MENU, _) => {
                exit_prompt::answer(o, commands, Some(Question::ToMenu));
            }
            (exit_prompt::CANCEL_DESKTOP | exit_prompt::CANCEL_MENU, _) => {
                exit_prompt::answer(o, commands, None);
            }
            ("cmdOpenHeroSaveMenu", _) => {
                let mode = match args.first() {
                    Some(Value::String(s)) if s == "save" => {
                        Some(crate::save_menu::SaveModalMode::Save)
                    }
                    Some(Value::String(s)) if s == "load" => {
                        Some(crate::save_menu::SaveModalMode::Load)
                    }
                    _ => None,
                };
                if let Some(mode) = mode {
                    let (open_id, other_id) = match mode {
                        crate::save_menu::SaveModalMode::Save => (
                            super::custom_menus::SAVE_GAME_ID,
                            super::custom_menus::LOAD_GAME_ID,
                        ),
                        crate::save_menu::SaveModalMode::Load => (
                            super::custom_menus::LOAD_GAME_ID,
                            super::custom_menus::SAVE_GAME_ID,
                        ),
                    };
                    if o.windows.is_open(other_id) {
                        o.windows.set_open(other_id, false);
                    }
                    super::custom_menus::open_builtin_menu(o, open_id);
                    if let Some(save_menu) = ctx.save_menu.as_deref_mut() {
                        save_menu.open_modal(mode);
                    }
                }
            }
            ("cmdOpenHeroMenubarSelect", _) => {
                let id = match args.first() {
                    Some(Value::String(s)) => s.as_str(),
                    _ => "",
                };
                match id {
                    // SWTOR's Log Out: back to character select.
                    "logout" => exit_prompt::ask(o, commands, Question::ToMenu),
                    "openhero_creator" => {
                        commands.insert_resource(crate::creator::CreatorRequest);
                    }
                    "openhero_wardrobe" => {
                        let opening = !o.windows.is_open(super::wardrobe_ui::WARDROBE_ID);
                        // Both show the preview.
                        if opening {
                            super::sheet_ui::set_open(o, super::sheet_ui::Which::Character, false);
                        }
                        super::custom_menus::toggle_builtin_menu(
                            o,
                            super::wardrobe_ui::WARDROBE_ID,
                        );
                    }
                    super::saber_bench::ID => super::saber_bench::toggle(o),
                    "openhero_spawner" => {
                        let opening = !o.windows.is_open(super::custom_menus::SPAWNER_ID);
                        super::custom_menus::toggle_builtin_menu(
                            o,
                            super::custom_menus::SPAWNER_ID,
                        );
                        if opening {
                            commands.insert_resource(crate::spawner::OpenRequest);
                        }
                    }
                    "openhero_remove_enemies" => {
                        commands.insert_resource(crate::spawner::RemoveRequest);
                    }
                    "openhero_map_picker" => {
                        let opening = !o.windows.is_open(super::custom_menus::TRAVEL_ID);
                        super::custom_menus::toggle_builtin_menu(o, super::custom_menus::TRAVEL_ID);
                        if opening {
                            commands.insert_resource(crate::area_stream::OpenPickerRequest);
                        }
                    }
                    "openhero_test_area" => {
                        commands.insert_resource(crate::TestAreaRequest);
                    }
                    id if crate::flashpoint_test::Request::of(id).is_some() => {
                        if let Some(request) = crate::flashpoint_test::Request::of(id) {
                            commands.queue(move |world: &mut World| request.run(world));
                        }
                    }
                    "openhero_reset_quests" => {
                        if game.talk.is_some() {
                            game.close_talk(true);
                        }
                        game.world.quests = sim::quests::Log::default();
                        crate::story::save_quests(game);
                        o.clear_missions_cache();
                        ctx.pending_rewards.clear(Some(&o.thread));
                        let msg = "quests: reset all quest states".to_string();
                        println!("{msg}");
                        game.log.push(msg);
                    }
                    "character_sheet" => {
                        super::sheet_ui::toggle(o, super::sheet_ui::Which::Character);
                    }
                    "disciplines" => super::sheet_ui::toggle_styles(o),
                    "inventory" => {
                        super::sheet_ui::toggle(o, super::sheet_ui::Which::Inventory);
                    }
                    "abilities" => {
                        super::game_windows::toggle(o, super::game_windows::Win::Abilities);
                    }
                    "mission_log" => super::input::toggle_mission_log(o),
                    "world_map" => {
                        o.map_open = !o.map_open;
                        o.open_panel("showWorldMap", vec![Value::Bool(o.map_open)]);
                        if o.map_open {
                            o.schedule_panel_sync();
                        }
                    }
                    "galaxy_map" => super::galaxy_map_ui::toggle(),
                    "interface_editor" => {
                        o.layout_editor_open = !o.layout_editor_open;
                        super::tactical_layout::sync(o);
                        o.thread.invoke(
                            "asInvokeOnToggleEditMode",
                            vec![Value::Bool(o.layout_editor_open)],
                        );
                    }
                    // The button cannot be reached while the window is open,
                    // so a second press is a double click.
                    "preferences" if crate::charselect::active() => {
                        super::preferences_ui::open(o, game);
                    }
                    "preferences" => {
                        super::preferences_ui::toggle(o, game);
                    }
                    "openhero_addons" | "openhero_mod_manager" => {
                        super::preferences_ui::open_addons(o, game);
                    }
                    id if id == super::preferences_ui::PREFERENCES_ID => {
                        super::preferences_ui::toggle(o, game);
                    }
                    "ship" => {
                        o.ship_open = !o.ship_open;
                        o.thread
                            .invoke("onChangedShipSheetEnabled", vec![Value::Bool(o.ship_open)]);
                    }
                    "crew_skills" => {
                        o.crew_skills_open = !o.crew_skills_open;
                        o.thread.invoke(
                            "onChangedGuiCrewSkillsEnabled",
                            vec![Value::Bool(o.crew_skills_open)],
                        );
                    }
                    other => {
                        if !other.is_empty() {
                            if super::custom_menus::is_builtin_custom_menu(other) {
                                super::custom_menus::toggle_builtin_menu(o, other);
                            } else if o.windows.toggle(other, &o.thread).is_none()
                                && flash_hud::menubar::find_item(other).is_some()
                            {
                                o.thread.call_external_callback(
                                    "onMenubarSelect",
                                    vec![Value::String(other.to_string())],
                                );
                            }
                        }
                    }
                }
            }
            // The minimap's zoom buttons and wheel (`Map.onMiniMapZoomChanged`).
            ("cmdSetMiniMapZoom", _) => {
                let zoom = match args.first() {
                    Some(Value::Number(z)) if z.is_finite() => Some(*z),
                    Some(Value::String(s)) => {
                        s.trim().parse::<f64>().ok().filter(|z| z.is_finite())
                    }
                    _ => None,
                };
                if let Some(z) = zoom {
                    let clamped = (z as f32).clamp(0.25, 4.0);
                    if (o.minimap_zoom - clamped).abs() > f32::EPSILON {
                        o.minimap_zoom = clamped;
                        o.last_minimap = None;
                    }
                }
            }
            (command @ ("cmdSetCompanionRole" | "cmdSelectCompanionRole"), _) => {
                // `cmdSetCompanionRole(companionID, role)` / `cmdSelectCompanionRole(contactID, role)`
                if let Some(role_num) = args.get(1).and_then(arg_u32)
                    && let Some(new_role) = super::companion_ui::swtor_role_to_sim(role_num)
                {
                    let target_spec = super::companion_ui::role_target(
                        command,
                        args.first(),
                        &o.alliance_contacts,
                        game.world.companions(),
                    );
                    if let Some(spec) = target_spec {
                        game.world.companions_mut().set_role(spec, new_role);
                    }
                }
            }
            ("cmdSummonCompanion", _) => {
                if game.world.companions().summoned_id().is_some() {
                    game.world.companions_mut().dismiss();
                } else {
                    let first_unlocked = game
                        .world
                        .companions()
                        .iter()
                        .find(|c| c.unlocked)
                        .map(|c| c.spec_id);
                    if let Some(spec_id) = first_unlocked {
                        game.world.companions_mut().summon(spec_id);
                    }
                }
            }
            ("cmdToggleCompanionQuickbar", _) => {
                let expanded = o.thread.companion_state().quickbar_expanded;
                o.thread
                    .invoke_function("onCompanionQuickbarToggle", vec![Value::Bool(expanded)]);
            }
            ("cmdCompanionQuickslotPressed", _) => {
                let slot = args.first().and_then(arg_u32);
                companion_press = companion_press.or_else(|| {
                    let (_, cb) = companion_of(game)?;
                    super::companion_ui::ability_in_slot(cb, slot?)
                });
            }
            // Which argument is the ability is not confirmed, so any that
            // names one of the companion's abilities counts.
            ("cmdToggleAutoCast", _) => {
                let ability = companion_of(game)
                    .and_then(|(_, cb)| super::companion_ui::ability_in_args(cb, &args));
                let summoned = game.world.companions().summoned_id();
                if let (Some(ability), Some(spec)) = (ability, summoned) {
                    game.world.companions_mut().toggle_ability(spec, ability.0);
                    crate::story::save_quests(game);
                } else {
                    info!("cmdToggleAutoCast {args:?} names no companion ability");
                }
            }
            ("cmdToggleAllianceWindow", _) => {
                o.alliance_open = !o.alliance_open;
                o.open_panel(
                    "onChangedAllianceWindowEnabled",
                    vec![Value::Bool(o.alliance_open)],
                );
                if o.alliance_open {
                    o.schedule_panel_sync();
                }
            }
            ("cmdChangeActiveContact", _) => {
                if let Some(spec) =
                    super::companion_ui::contact_of(&o.alliance_contacts, args.first())
                        .and_then(|c| c.npc_spec)
                {
                    game.world.companions_mut().summon(spec);
                }
            }
            ("cmdChangeActiveContactByFQN", _) => {
                if let Some(Value::String(fqn)) = args.first()
                    && let Some(spec) = o
                        .alliance_contacts
                        .iter()
                        .find(|c| c.record.eq_ignore_ascii_case(fqn))
                        .and_then(|c| c.npc_spec)
                {
                    game.world.companions_mut().summon(spec);
                }
            }
            ("cmdActivateAlert", _) => {
                let alert_id = args.first().and_then(|v| match v {
                    Value::Number(n) if n.is_finite() => Some(*n as u64),
                    _ => None,
                });
                let has_alert = |c: &&swtor_world::companions::ContactEntry| {
                    c.alerts.iter().any(|a| Some(a.id) == alert_id)
                };
                let contact = super::companion_ui::contact_of(&o.alliance_contacts, args.get(1))
                    .or_else(|| o.alliance_contacts.iter().find(has_alert));
                if let Some(contact) = contact {
                    if let Some(quest_id) = contact
                        .alerts
                        .iter()
                        .find(|a| Some(a.id) == alert_id)
                        .and_then(|a| a.quest_id)
                        && game.world.quests.progress(quest_id).is_none()
                    {
                        game.world.quests.take(quest_id);
                    }
                    o.thread.invoke(
                        "asAllianceViewContact",
                        vec![Value::Number(contact.id as f64)],
                    );
                }
            }
            ("cmdTravelToContact", _) => {
                if let Some(cid) = args.first().and_then(|v| match v {
                    Value::Number(n) if n.is_finite() => Some(*n as u64),
                    _ => None,
                }) {
                    o.thread
                        .invoke("asAllianceViewContact", vec![Value::Number(cid as f64)]);
                    if let Some(contact) =
                        super::companion_ui::contact_of(&o.alliance_contacts, args.first())
                        && let Some(area_id) = contact.area_id
                        && contact.area_available
                    {
                        let area_str = area_id.to_string();
                        let map_note_id = contact.map_note_id;
                        let contact_name = contact.name.clone();
                        commands.queue(move |world: &mut World| {
                            let same_area = world
                                .get_resource::<viewer::AreaPlay>()
                                .is_some_and(|a| a.id == area_str);
                            if same_area {
                                if let (Some(note_id), Some(inst), Some(cat)) = (
                                    map_note_id,
                                    world.get_resource::<viewer::SharedInstall>(),
                                    world.get_resource::<viewer::SharedCatalog>(),
                                ) && let Some(note) =
                                    swtor_world::map_notes::load(&inst.0, &cat.0, &area_str)
                                        .into_iter()
                                        .find(|n| n.id == note_id)
                                {
                                    let target_feet = {
                                        let mut feet = fmt_swtor::math::V3::from_array(note.at);
                                        if let Some(mut walk) =
                                            world.get_resource_mut::<crate::Walk>()
                                        {
                                            feet = walk.collision.spawn_feet(&walk.body, feet);
                                            walk.motion = viewer::collision::Motion {
                                                feet,
                                                ..Default::default()
                                            };
                                        }
                                        feet
                                    };
                                    if let Some(mut g) = world.get_resource_mut::<crate::Game>() {
                                        let sim_at =
                                            viewer::from_bevy(viewer::area_to_bevy(target_feet))
                                                .map(|x| x.round() as i32);
                                        if let Some(me) = g
                                            .world
                                            .units
                                            .iter_mut()
                                            .find(|u| u.id == sim::demo::PLAYER)
                                        {
                                            me.position = sim_at;
                                        }
                                        g.log.push(format!("Traveled to {contact_name}."));
                                    }
                                }
                            } else {
                                crate::area_exits::ask_galaxy_trip(
                                    crate::area_exits::GalaxyTrip::To {
                                        area: area_str,
                                        script: None,
                                    },
                                );
                            }
                        });
                    }
                }
            }
            ("cmdPlaySound", _) => {
                if o.shown
                    && let Some(Value::String(sound)) = args.first()
                {
                    crate::ui_sound::request(sound);
                }
            }
            _ => debug!("SWTOR HUD sent {name} {args:?}, which nothing answers yet"),
        }
    }
    if let Some(ability) = companion_press
        && let Some(companion) = companion_of(game).map(|(id, _)| id)
        && game
            .world
            .press_companion_ability(companion, ability)
            .is_err()
    {
        warn_player(o, "Your companion cannot act now.");
    }
}

/// Grants and summons the first companion unlocked by the player's class story.
fn grant_starter_companion(o: &mut Overlay, game: &mut crate::Game, ctx: &mut CommandContext<'_>) {
    let class_label =
        crate::charselect::origin_label().unwrap_or_else(|| super::inventory_ui::origin());
    let (fqn, display) = match class_label.to_ascii_lowercase().as_str() {
        s if s.contains("knight") => ("npc.companion.jedi_knight.t7", "T7-O1"),
        s if s.contains("consular") => ("npc.companion.jedi_consular.qyzen_fess", "Qyzen Fess"),
        s if s.contains("trooper") => ("npc.companion.trooper.aric_jorgan", "Aric Jorgan"),
        s if s.contains("smuggler") => ("npc.companion.smuggler.corso_riggs", "Corso Riggs"),
        s if s.contains("warrior") => ("npc.companion.sith_warrior.vette", "Vette"),
        s if s.contains("inquisitor") => ("npc.companion.sith_inquisitor.khem_val", "Khem Val"),
        s if s.contains("bounty") || s.contains("hunter") => {
            ("npc.companion.bounty_hunter.mako", "Mako")
        }
        s if s.contains("agent") => ("npc.companion.imperial_agent.kaliyo", "Kaliyo Djannis"),
        _ => ("npc.companion.jedi_knight.t7", "T7-O1"),
    };
    let roster_opt = ctx
        .active_companion
        .as_deref()
        .and_then(|a| a.roster.clone())
        .or_else(|| {
            let install = ctx.install.as_deref()?;
            let catalog = ctx.catalog.as_deref()?;
            let roster = swtor_world::companions::read(&install.0, &catalog.0, "en-us");
            if let Some(active) = ctx.active_companion.as_deref_mut() {
                active.roster = Some(roster.clone());
            }
            Some(roster)
        });
    let Some(roster) = roster_opt else {
        let msg = "companion: install/catalog not ready to look up starter companion".to_string();
        game.log.push(msg);
        return;
    };
    let found = roster.companions.iter().find(|c| {
        c.record.eq_ignore_ascii_case(fqn)
            || c.display
                .as_deref()
                .is_some_and(|d| d.eq_ignore_ascii_case(display))
    });
    if let Some(comp) = found {
        game.world.companions_mut().grant(comp.spec);
        game.world.companions_mut().summon(comp.spec);
        super::preferences_ui::close(o, game);
        let comp_name = comp.display.as_deref().unwrap_or(display);
        let msg = format!("companion: granted and summoned {comp_name} ({class_label})");
        println!("{msg}");
        game.log.push(msg);
    } else {
        let msg = format!("companion: could not find starter companion {display} ({fqn})");
        game.log.push(msg);
    }
}

/// The held mission that the mission log knows by `short_id`, the low half of
/// its record's id. A finished mission is not in the mission log.
fn held_mission(log: &sim::quests::Log, short_id: u32) -> Option<u64> {
    log.iter()
        .find(|(id, at)| {
            matches!(at, sim::quests::Progress::At(_)) && (*id as u32).max(1) == short_id
        })
        .map(|(id, _)| id)
}

/// Gives up a held mission and saves the mission log at once. The mission
/// watcher (`story::follow_conversations`) then runs the mission's scripts for
/// giving it up.
fn abandon_mission(game: &mut crate::Game, id: u64) {
    // Left first, or leaving it later would bring the mission back.
    if game.talk.is_some() {
        game.close_talk(true);
    }
    game.world.quests.abandon(id);
    crate::story::save_quests(game);
}

/// Resolves a discipline selection index from either a GOM record lookup
/// (`by_id`) or a 1-based list position (`n`) within `loadout_len`.
#[cfg(test)]
fn select_discipline_index(by_id: Option<usize>, n: f64, loadout_len: usize) -> Option<usize> {
    let idx = if let Some(idx) = by_id {
        idx
    } else if n.is_finite() && n >= 1.0 {
        (n as usize).saturating_sub(1)
    } else {
        return None;
    };
    (idx < loadout_len).then_some(idx)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::flash::vendor::{BuybackEntry, VENDOR_BUYBACK_ID_BASE, VendorSession};
    use flash_hud::panels::ItemEntry;

    #[test]
    fn only_a_held_mission_answers_to_its_short_id() {
        let mut log = sim::quests::Log::default();
        // Both records end in the same half, and the first one is finished.
        let (done, held) = (0xe000_0001_0000_0042, 0xe000_0002_0000_0042);
        log.take(done);
        log.finish(done);
        assert_eq!(held_mission(&log, 0x42), None);
        log.take(held);
        assert_eq!(held_mission(&log, 0x42), Some(held));
        assert_eq!(held_mission(&log, 0x43), None);
    }

    #[test]
    fn an_abandoned_mission_leaves_the_log_and_asks_for_a_save() {
        let mut game = crate::config::new_game(false);
        // A held save only notes that the log has to be written, so this test
        // writes no file.
        game.scene.intro_waits = true;
        game.world.quests.take(0x42);
        game.world.quests.take(0x43);
        abandon_mission(&mut game, 0x42);
        assert_eq!(game.world.quests.progress(0x42), None);
        assert!(game.world.quests.progress(0x43).is_some());
        assert!(
            game.world.quests.abandoned().eq([0x42]),
            "who gave it can give it again"
        );
        assert!(game.scene.quests_unsaved);
        // The mission can be taken again, from its first step.
        game.world.quests.take(0x42);
        assert_eq!(
            game.world.quests.progress(0x42),
            Some(sim::quests::Progress::At(1))
        );
    }

    #[test]
    fn the_movie_hears_that_its_own_windows_are_closed() {
        let event = |window: &str| closed_window_toggle(window).and_then(closed_event);
        assert_eq!(event("LogWindow"), Some("onChangedMissionLogEnabled"));
        assert_eq!(event("ShipWindow"), Some("onChangedShipSheetEnabled"));
        assert_eq!(event("CrewSkills"), Some("onChangedGuiCrewSkillsEnabled"));
        // OpenHero draws these, or closes them in another way.
        for other in ["Inventory", "CharacterSheet", "Preferences", "WorldMap"] {
            assert_eq!(event(other), None, "{other}");
        }
    }

    #[test]
    fn a_rule_option_names_its_rule_and_no_other_option() {
        use input::options::ActionRule;
        for rule in ActionRule::ALL {
            assert_eq!(
                action_rule_of(&format!("openhero_{}", rule.key())),
                Some(rule)
            );
        }
        for other in ["openhero_action_double_tap_dodge", "action_dodge"] {
            assert_eq!(action_rule_of(other), None, "{other}");
        }
    }

    #[test]
    fn select_discipline_index_maps_record_and_positional_ids() {
        assert_eq!(select_discipline_index(Some(4), 1614091234.0, 6), Some(4));
        assert_eq!(select_discipline_index(None, 1.0, 6), Some(0));
        assert_eq!(select_discipline_index(None, 6.0, 6), Some(5));
        assert_eq!(select_discipline_index(None, 0.0, 6), None);
        assert_eq!(select_discipline_index(None, -1.0, 6), None);
        assert_eq!(select_discipline_index(None, 7.0, 6), None);
        assert_eq!(select_discipline_index(None, f64::NAN, 6), None);
    }

    #[test]
    fn select_discipline_index_round_trips_64bit_gom_ids_via_f64() {
        let cases = [
            (0xe000_1269_e21e_3999_u64, "dis.guardian.defense", 0_usize),
            (
                0xe000_d017_df5c_81fb_u64,
                "dis.sentinel.concentration",
                4_usize,
            ),
        ];
        let roster = swtor_world::classes::ClassRoster {
            base_classes: Vec::new(),
            advanced_classes: Vec::new(),
            disciplines: cases
                .iter()
                .map(|(id, fqn, _)| swtor_world::classes::Discipline {
                    id: *id,
                    fqn: (*fqn).to_string(),
                    key: fqn.rsplit('.').next().unwrap_or(fqn).to_string(),
                    display_name: (*fqn).to_string(),
                    tab_name: String::new(),
                    ui_icon: None,
                    role: Some(4),
                    ability_package_ids: Vec::new(),
                    is_ranged: false,
                    uses_tech: false,
                    utility_package_id: None,
                    unlock_level_to_utility_choices: std::collections::BTreeMap::new(),
                    utility_bit_to_unlocked_asset: std::collections::BTreeMap::new(),
                    unlocked_asset_to_utility_bit: std::collections::BTreeMap::new(),
                    utility_bit_to_unlock_level: std::collections::BTreeMap::new(),
                    unlock_level_to_default_utility_bit: std::collections::BTreeMap::new(),
                    upgraded_ability_ids: Vec::new(),
                    off_role: None,
                    role_details_id: None,
                })
                .collect(),
        };
        let loadout_len = input::options::DISCIPLINES[0].len();
        for (id, _, expected) in cases {
            assert_ne!(id & 0x7ff, 0);
            let Value::Number(n) = Value::Number(id as f64) else {
                panic!("expected number");
            };
            let by_id = (n.is_finite() && n >= 1.0)
                .then(|| super::super::discipline::discipline_index_in_roster(&roster, 0, n as u64))
                .flatten();
            assert_eq!(
                select_discipline_index(by_id, n, loadout_len),
                Some(expected)
            );
        }
    }

    #[test]
    fn vendor_use_route_intercepts_buyback_and_bag_ids_but_lets_equipped_fall_through() {
        let mut inv = inventory_ui::PlayerInventory::default();
        inv.ensure_seeded("Jedi Knight", 1, None, None);

        let mut vendor = VendorSession::default();
        vendor.open = true;
        vendor.buyback = vec![BuybackEntry {
            item: ItemEntry {
                id: 55_001,
                name: "Sold Belt".into(),
                ..Default::default()
            },
            record: None,
            price: 50,
            sell_value: 50,
            armor_type: String::new(),
        }];

        // Buyback UI ID routes to buyback.
        assert_eq!(
            vendor_use_route(&vendor, &inv, VENDOR_BUYBACK_ID_BASE),
            Some(VendorUseRoute::Buyback(VENDOR_BUYBACK_ID_BASE))
        );

        // Bag item ID (9102 in slot 2) routes to sell.
        assert_eq!(
            vendor_use_route(&vendor, &inv, 9102),
            Some(VendorUseRoute::SellBag(9102))
        );

        // Raw slot number 1..=50 is never treated as a bag item ID.
        assert_eq!(vendor_use_route(&vendor, &inv, 1), None);

        // Equipped item ID (9003 in chest slot) is NOT intercepted while vendor is open,
        // so cmdUseItem falls through to inventory.use_item_by_id to unequip it.
        assert_eq!(vendor_use_route(&vendor, &inv, 9003), None);
        assert_eq!(
            inv.use_item_by_id(9003),
            inventory_ui::UseItemOutcome::Unequipped {
                item_name: "Initiate's Tunic".into(),
                bag_slot: 7,
            }
        );

        // Closed vendor never intercepts.
        vendor.open = false;
        assert_eq!(
            vendor_use_route(&vendor, &inv, VENDOR_BUYBACK_ID_BASE),
            None
        );
        assert_eq!(vendor_use_route(&vendor, &inv, 9102), None);
    }
}
