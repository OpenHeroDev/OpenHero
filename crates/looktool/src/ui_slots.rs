//! Left-column Equipment Slots panel for the Outfit Designer.
//!
//! Displays the nine equipment slots (`Head` through `Offhand`) with item
//! thumbnails, resolved names, dye or crystal swatches, weapon tuning badges,
//! clear buttons, slot quick actions (`Items`, `Dye`, `Crystal`, `Tuning`),
//! and the `Hide Head Slot` and `Unify Colors` toggles.

use eframe::egui;
use swtor_world::designer_catalog::DesignerCatalog;

use crate::ui_browser::{ThumbnailManager, crystal_swatch_colors, dye_swatch_colors};
use looktool::designer_state::DesignerState;
use looktool::url::{BrowseMode, Gender, OutfitBase, OutfitSlot};

/// Draws the equipment slots list and outfit options in the left column,
/// returning true when the outfit state changed.
pub fn show_slots_panel(
    ui: &mut egui::Ui,
    catalog: Option<&DesignerCatalog>,
    thumb_mgr: &mut ThumbnailManager,
    state: &mut DesignerState,
) -> bool {
    let mut changed = false;
    let compare_active = state.query().compare;

    ui.horizontal(|ui| {
        ui.strong("Equipment Slots");
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let mut unify = state.displayed_query().outfit.unify_colors;
            if ui
                .add_enabled(
                    !compare_active,
                    egui::Checkbox::new(&mut unify, "Unify Colors"),
                )
                .on_hover_text("Matches non-chest armor colors to the chest slot.")
                .changed()
            {
                state.set_unify_colors(unify);
                changed = true;
            }

            let mut hide_head = state.displayed_query().outfit.hide_head;
            if ui
                .add_enabled(
                    !compare_active,
                    egui::Checkbox::new(&mut hide_head, "Hide Head"),
                )
                .on_hover_text("Hides equipped headgear while keeping character head and hair.")
                .changed()
            {
                state.set_hide_head(hide_head);
                changed = true;
            }
        });
    });

    // Show active base set or NPC preset banner when present.
    let active_base = state.displayed_query().outfit.base;
    if let Some(base) = active_base {
        ui.horizontal_wrapped(|ui| {
            let base_label = match base {
                OutfitBase::Set(set_id) => catalog
                    .and_then(|cat| {
                        cat.collection_set(set_id)
                            .and_then(|s| cat.collection_set_name(s))
                    })
                    .map(|name| format!("Set: {name}"))
                    .unwrap_or_else(|| format!("Set: s{set_id}")),
                OutfitBase::Npc(npc_id) => catalog
                    .and_then(|cat| cat.npc(npc_id))
                    .map(|npc| format!("NPC: {}", npc.fqn))
                    .unwrap_or_else(|| format!("NPC: n{npc_id}")),
            };
            ui.small(base_label);

            if matches!(base, OutfitBase::Npc(_)) {
                let mut use_npc_wearer = state
                    .displayed_query()
                    .wearer
                    .as_deref()
                    .is_some_and(|w| w.eq_ignore_ascii_case("npc"));
                if ui
                    .add_enabled(
                        !compare_active,
                        egui::Checkbox::new(&mut use_npc_wearer, "Use NPC Appearance"),
                    )
                    .changed()
                {
                    state.set_wearer(use_npc_wearer.then(|| "npc".to_string()));
                    changed = true;
                }
            }
        });
    }

    ui.separator();

    let effective = state.effective_outfit();
    let active_slot = state.query().slot;
    let ctx = ui.ctx().clone();
    let body_idx = state
        .displayed_query()
        .look
        .first()
        .copied()
        .unwrap_or(2)
        .saturating_sub(1)
        .min(3) as usize;
    let body_type = match state.displayed_query().gender {
        Gender::Female => ["bfs", "bfn", "bfa", "bfb"][body_idx],
        Gender::Male => ["bms", "bmn", "bma", "bmf"][body_idx],
    };
    let class_id =
        catalog.and_then(|cat| cat.class_id(state.displayed_query().origin.background_key()));

    for slot in OutfitSlot::ALL {
        let eff = effective.slot(slot);
        let is_active = active_slot == slot;
        let item_name = match (eff.item_id, catalog) {
            (Some(id), Some(cat)) => cat
                .item(id)
                .map(|it| it.name.clone())
                .unwrap_or_else(|| format!("Item {id}")),
            (Some(id), None) => format!("Item {id}"),
            (None, _) => {
                if matches!(
                    base_npc_slot_present(catalog, active_base, slot),
                    Some(true)
                ) {
                    "NPC Gear".to_string()
                } else {
                    "Empty".to_string()
                }
            }
        };

        let frame = if is_active {
            egui::Frame::group(ui.style())
                .fill(ui.visuals().selection.bg_fill.gamma_multiply(0.35))
                .stroke(ui.visuals().selection.stroke)
        } else {
            egui::Frame::group(ui.style()).fill(ui.visuals().faint_bg_color)
        };

        frame.show(ui, |ui| {
            ui.horizontal(|ui| {
                // Item thumbnail or empty placeholder.
                let thumb_size = egui::vec2(34.0, 34.0);
                let tex = eff.item_id.and_then(|id| {
                    catalog
                        .and_then(|cat| thumb_mgr.item_texture(&ctx, cat, body_type, class_id, id))
                });
                if let Some(tex) = tex {
                    ui.add(
                        egui::Image::new(egui::load::SizedTexture::new(tex.id(), thumb_size))
                            .fit_to_exact_size(thumb_size),
                    );
                } else {
                    let (rect, _) = ui.allocate_exact_size(thumb_size, egui::Sense::hover());
                    ui.painter()
                        .rect_filled(rect, 3.0, ui.visuals().extreme_bg_color);
                }

                // Slot title, item name, and active dye/crystal/tuning indicators.
                ui.vertical(|ui| {
                    ui.horizontal(|ui| {
                        if ui
                            .selectable_label(
                                is_active,
                                egui::RichText::new(slot.display_name()).strong(),
                            )
                            .clicked()
                        {
                            state.set_slot(slot);
                            state.set_browse(BrowseMode::Items);
                        }

                        if eff.hidden {
                            ui.small("(Hidden)");
                        } else if eff.unified_to_chest {
                            ui.small("(Unified)");
                        }
                    });

                    let name_text = if eff.item_id.is_some() {
                        egui::RichText::new(item_name.as_str())
                    } else {
                        egui::RichText::new(item_name.as_str()).weak()
                    };
                    ui.add(egui::Label::new(name_text).truncate());

                    // Dye / crystal / tuning row when equipped or customized.
                    if slot.is_armor() && eff.dye_id.is_some() {
                        let dye_id = eff.dye_id.unwrap_or(0);
                        ui.horizontal(|ui| {
                            if let Some(cat) = catalog {
                                let (pri, sec, _, _) = dye_swatch_colors(cat, dye_id);
                                let tex = thumb_mgr.dye_texture(
                                    &ctx,
                                    &format!("slot_{dye_id}"),
                                    pri,
                                    sec,
                                );
                                let sw_size = egui::vec2(16.0, 16.0);
                                ui.add(
                                    egui::Image::new(egui::load::SizedTexture::new(
                                        tex.id(),
                                        sw_size,
                                    ))
                                    .fit_to_exact_size(sw_size),
                                );
                            }
                            let dye_name = catalog
                                .and_then(|cat| cat.dye(dye_id))
                                .map(|d| d.name.as_str())
                                .unwrap_or("Dye");
                            ui.small(dye_name);
                            if !eff.unified_to_chest
                                && ui
                                    .add_enabled(!compare_active, egui::Button::new("×").small())
                                    .on_hover_text("Clear this slot dye.")
                                    .clicked()
                            {
                                state.clear_dye(slot);
                                changed = true;
                            }
                        });
                    } else if slot.is_weapon()
                        && (eff.crystal_id.is_some() || eff.tuning_id.is_some())
                    {
                        ui.horizontal_wrapped(|ui| {
                            if let Some(cid) = eff.crystal_id {
                                if let Some(cat) = catalog {
                                    let (core, glow) = crystal_swatch_colors(cat, cid);
                                    let tex = thumb_mgr.crystal_texture(
                                        &ctx,
                                        &format!("slot_c_{cid}"),
                                        core,
                                        glow,
                                    );
                                    let sw_size = egui::vec2(16.0, 16.0);
                                    ui.add(
                                        egui::Image::new(egui::load::SizedTexture::new(
                                            tex.id(),
                                            sw_size,
                                        ))
                                        .fit_to_exact_size(sw_size),
                                    );
                                }
                                let cname = catalog
                                    .and_then(|cat| cat.crystals.get(&cid))
                                    .map(|c| c.name.as_str())
                                    .unwrap_or("Crystal");
                                ui.small(cname);
                                if ui
                                    .add_enabled(!compare_active, egui::Button::new("×").small())
                                    .on_hover_text("Clear crystal.")
                                    .clicked()
                                {
                                    state.set_crystal(slot, 0);
                                    changed = true;
                                }
                            }
                            if let Some(tid) = eff.tuning_id {
                                let tname = catalog
                                    .and_then(|cat| cat.tunings.get(&tid))
                                    .map(|t| t.name.as_str())
                                    .unwrap_or("Tuning");
                                ui.small(format!("[{tname}]"));
                                if ui
                                    .add_enabled(!compare_active, egui::Button::new("×").small())
                                    .on_hover_text("Clear tuning.")
                                    .clicked()
                                {
                                    state.set_tuning(slot, 0);
                                    changed = true;
                                }
                            }
                        });
                    }
                });

                // Right-aligned quick action buttons.
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let can_clear = eff.item_id.is_some()
                        || state
                            .displayed_query()
                            .outfit
                            .slots
                            .get(&slot)
                            .is_some_and(|&v| v != 0);
                    if can_clear
                        && ui
                            .add_enabled(!compare_active, egui::Button::new("×").small())
                            .on_hover_text("Clear this slot to empty.")
                            .clicked()
                    {
                        state.clear_slot(slot);
                        changed = true;
                    }

                    if slot.is_armor() {
                        if ui.small_button("Dye").clicked() {
                            state.set_slot(slot);
                            state.set_browse(BrowseMode::Dyes);
                        }
                    } else {
                        if ui.small_button("Tuning").clicked() {
                            state.set_slot(slot);
                            state.set_browse(BrowseMode::Tunings);
                        }
                        if ui.small_button("Crystal").clicked() {
                            state.set_slot(slot);
                            state.set_browse(BrowseMode::Crystals);
                        }
                    }

                    if ui.small_button("Items").clicked() {
                        state.set_slot(slot);
                        state.set_browse(BrowseMode::Items);
                    }
                });
            });
        });
    }

    changed
}

fn base_npc_slot_present(
    catalog: Option<&DesignerCatalog>,
    base: Option<OutfitBase>,
    slot: OutfitSlot,
) -> Option<bool> {
    let OutfitBase::Npc(npc_id) = base? else {
        return None;
    };
    let cat = catalog?;
    let (app, _) = cat.npc_appearance(npc_id)?;
    let app_name = slot.app_slot_name();
    Some(
        app.slots
            .iter()
            .any(|s| s.slot.eq_ignore_ascii_case(app_name)),
    )
}
