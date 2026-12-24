//! Toolbar controls, viewport overlay HUD, and modal dialogs for URL
//! import/export, `.look` saving, and SWTOR Mod Manager `.zip` export.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use eframe::egui;
use swtor_world::designer_catalog::DesignerCatalog;
use tor_vfs::Install;

use crate::ui_sliders::active_slider_counts;
use looktool::designer_state::{DesignerState, OutfitBase};
use looktool::gl::{CameraPreset, Preview};
use looktool::manager;
use looktool::modpkg::{Mod, Node, zip_file_name};
use looktool::npcs::Npc;
use looktool::preview;
use looktool::record::{self, Edit, Hues};
use looktool::settings;
use looktool::url::{
    CameraCoords, Gender, OriginSlug, OutfitSlot, ScenePreset, SpeciesSlug, WeaponStance,
};

/// Persistent UI state for dialogs and overlay controls.
pub struct ModalsState {
    pub url_modal_open: bool,
    pub url_input: String,
    pub url_feedback: Option<String>,

    pub look_modal_open: bool,
    pub look_path: String,
    pub look_key: String,
    pub look_feedback: Option<String>,

    pub mod_modal_open: bool,
    pub save_name: String,
    pub save_dir: String,
    pub mods_dir: String,
    pub mods_listed: Vec<String>,
    pub target_npc_filter: String,
    pub selected_target_npc: Option<usize>,
    pub pending: BTreeMap<String, Vec<u8>>,
    pub written: Vec<String>,

    pub camera_numeric_open: bool,
    pub diagnostics_open: bool,
}

impl ModalsState {
    pub fn new() -> Self {
        let save_dir = settings::folder()
            .filter(|folder| Path::new(folder).is_dir())
            .or_else(|| manager::folder().map(|path| path.display().to_string()))
            .unwrap_or_else(|| std::env::var("HOME").unwrap_or_default());
        let look_path = if save_dir.is_empty() {
            "outfit.look".to_string()
        } else {
            Path::new(&save_dir)
                .join("outfit.look")
                .display()
                .to_string()
        };
        Self {
            url_modal_open: false,
            url_input: String::new(),
            url_feedback: None,

            look_modal_open: false,
            look_path,
            look_key: "player".to_string(),
            look_feedback: None,

            mod_modal_open: false,
            save_name: "Custom Outfit".to_string(),
            save_dir,
            mods_dir: String::new(),
            mods_listed: Vec::new(),
            target_npc_filter: String::new(),
            selected_target_npc: None,
            pending: BTreeMap::new(),
            written: Vec::new(),

            camera_numeric_open: false,
            diagnostics_open: false,
        }
    }
}

impl Default for ModalsState {
    fn default() -> Self {
        Self::new()
    }
}

/// Draws the designer identity, history, compare, randomize, and import/export controls
/// inside the top toolbar and returns true if the character state changed.
pub fn show_designer_toolbar(
    ui: &mut egui::Ui,
    catalog: Option<&DesignerCatalog>,
    state: &mut DesignerState,
    modals: &mut ModalsState,
    random_counter: &mut u64,
) -> bool {
    let mut state_changed = false;
    let compare_active = state.query().compare;

    ui.horizontal_wrapped(|ui| {
        // Origin selector (8 playable origins).
        let mut origin = state.query().origin;
        ui.label("Origin");
        ui.add_enabled_ui(!compare_active, |ui| {
            egui::ComboBox::from_id_salt("toolbar_origin_combo")
                .selected_text(origin.display_name())
                .width(122.0)
                .show_ui(ui, |ui| {
                    for cand in OriginSlug::ALL {
                        if ui
                            .selectable_value(&mut origin, cand, cand.display_name())
                            .changed()
                        {
                            state.set_origin(origin);
                            state_changed = true;
                        }
                    }
                });
        });

        // Species selector (14 slugs).
        let mut species = state.query().species;
        ui.label("Species");
        ui.add_enabled_ui(!compare_active, |ui| {
            egui::ComboBox::from_id_salt("toolbar_species_combo")
                .selected_text(species.display_name())
                .width(136.0)
                .show_ui(ui, |ui| {
                    for cand in SpeciesSlug::ALL {
                        if ui
                            .selectable_value(&mut species, cand, cand.display_name())
                            .changed()
                        {
                            state.set_species(species);
                            state_changed = true;
                        }
                    }
                });
        });

        // Gender toggle (Female / Male).
        let gender = state.query().gender;
        ui.add_enabled_ui(!compare_active, |ui| {
            if ui
                .selectable_label(gender == Gender::Female, "Female")
                .clicked()
            {
                state.set_gender(Gender::Female);
                state_changed = true;
            }
            if ui
                .selectable_label(gender == Gender::Male, "Male")
                .clicked()
            {
                state.set_gender(Gender::Male);
                state_changed = true;
            }
        });

        ui.separator();

        // Undo / Redo.
        if ui
            .add_enabled(state.can_undo(), egui::Button::new("Undo"))
            .on_hover_text("Undo last outfit or look change (Ctrl+Z).")
            .clicked()
        {
            if state.undo() {
                state_changed = true;
            }
        }
        if ui
            .add_enabled(state.can_redo(), egui::Button::new("Redo"))
            .on_hover_text("Redo undone change (Ctrl+Y).")
            .clicked()
        {
            if state.redo() {
                state_changed = true;
            }
        }

        // Compare Original toggle.
        let mut compare = state.query().compare;
        if ui
            .toggle_value(&mut compare, "Compare Original")
            .on_hover_text("Switches the viewport between the original baseline and your edits.")
            .changed()
        {
            state.set_compare(compare);
            state_changed = true;
        }

        // Randomize Look button.
        let counts = active_slider_counts(catalog, state);
        if ui
            .add_enabled(
                !compare_active && !counts.is_empty(),
                egui::Button::new("Randomize Look"),
            )
            .on_hover_text("Randomizes unlocked customization sliders.")
            .clicked()
        {
            *random_counter = random_counter.wrapping_add(1);
            let seed = 0x9E37_79B9_7F4A_7C15_u64 ^ (*random_counter).wrapping_mul(0xBF58_476D);
            state.randomize_look(&counts, seed);
            state_changed = true;
        }

        ui.separator();

        if ui
            .button("URL Import/Export…")
            .on_hover_text("Copies or imports a Jedipedia-format Outfit Designer URL.")
            .clicked()
        {
            modals.url_input = state.to_url();
            modals.url_feedback = None;
            modals.url_modal_open = true;
        }

        if ui
            .button("Save .look…")
            .on_hover_text("Writes the current outfit as an OpenHero .look file.")
            .clicked()
        {
            modals.look_feedback = None;
            modals.look_modal_open = true;
        }

        let staged_count = modals.pending.len();
        let mod_btn_label = if staged_count > 0 {
            format!("Export Mod .zip ({staged_count})…")
        } else {
            "Export Mod .zip…".to_string()
        };
        if ui
            .button(mod_btn_label)
            .on_hover_text(
                "Stages onto an NPC record and exports a SWTOR Mod Manager .zip package.",
            )
            .clicked()
        {
            modals.mod_modal_open = true;
        }
    });

    state_changed
}

/// Draws the viewport overlay HUD (camera presets, numeric editor, scene lighting,
/// weapon stance, focus toggle, and non-blocking loading/diagnostics pill).
///
/// Returns true if a scene-affecting toggle (such as weapon stance) changed.
pub fn show_viewport_overlay(
    ui: &mut egui::Ui,
    viewport_rect: egui::Rect,
    preview: &Preview,
    state: &mut DesignerState,
    modals: &mut ModalsState,
    loading_message: Option<&str>,
    diagnostics: &[String],
) -> bool {
    let mut scene_changed = false;
    let margin = 10.0;
    let inner_rect = viewport_rect.shrink(margin);

    // Top overlay bar: camera presets + scene lighting + weapon stance + focus toggle.
    let top_rect = egui::Rect::from_min_max(
        inner_rect.min,
        egui::pos2(
            inner_rect.max.x,
            (inner_rect.min.y + 180.0).min(inner_rect.max.y),
        ),
    );
    ui.scope_builder(egui::UiBuilder::new().max_rect(top_rect), |ui| {
        egui::Frame::window(ui.style())
            .fill(egui::Color32::from_rgba_unmultiplied(18, 22, 28, 210))
            .inner_margin(egui::Margin::symmetric(8, 6))
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    // Camera preset pills.
                    for preset in CameraPreset::ALL {
                        if ui.small_button(preset.display_name()).clicked() {
                            if preset == CameraPreset::Reset {
                                preview.reset_view();
                                state.reset_camera();
                            } else {
                                preview.apply_camera_preset(preset);
                                state.set_camera(preview.camera_coords());
                            }
                        }
                    }

                    if ui
                        .selectable_label(modals.camera_numeric_open, "Coords")
                        .on_hover_text("Opens numeric camera (turn, zoom, x, y) controls.")
                        .clicked()
                    {
                        modals.camera_numeric_open = !modals.camera_numeric_open;
                    }

                    ui.separator();

                    // Scene lighting preset selector.
                    let mut scene_preset = state.query().scene.unwrap_or(ScenePreset::Hangar);
                    egui::ComboBox::from_id_salt("viewport_scene_preset")
                        .selected_text(format!("Scene: {}", scene_preset.display_name()))
                        .width(126.0)
                        .show_ui(ui, |ui| {
                            for cand in ScenePreset::ALL {
                                if ui
                                    .selectable_value(&mut scene_preset, cand, cand.display_name())
                                    .changed()
                                {
                                    state.set_scene(Some(scene_preset));
                                    preview.set_scene_preset(scene_preset);
                                }
                            }
                        });

                    // Weapon Draw / Stow stance toggle.
                    let current_stance = state.query().stance.unwrap_or(WeaponStance::Drawn);
                    let next_stance = match current_stance {
                        WeaponStance::Drawn => WeaponStance::Stowed,
                        WeaponStance::Stowed => WeaponStance::Drawn,
                    };
                    let stance_label = match current_stance {
                        WeaponStance::Drawn => "Weapons: Drawn",
                        WeaponStance::Stowed => "Weapons: Stowed",
                    };
                    if ui
                        .button(stance_label)
                        .on_hover_text("Toggles weapons between hand-drawn and hip/back-stowed.")
                        .clicked()
                    {
                        state.set_stance(Some(next_stance));
                        preview.set_weapon_stance(next_stance);
                        scene_changed = true;
                    }

                    // Focus mode toggle (collapses sidebars).
                    let mut focus = state.query().focus;
                    if ui
                        .toggle_value(&mut focus, "Focus")
                        .on_hover_text("Collapses the left and right sidebars.")
                        .changed()
                    {
                        state.set_focus(focus);
                    }
                });

                // Collapsible numeric camera (turn, zoom, x, y) editor.
                if modals.camera_numeric_open {
                    ui.separator();
                    let mut coords = preview.camera_coords();
                    let mut edited = false;
                    ui.horizontal_wrapped(|ui| {
                        ui.label("turn");
                        edited |= ui
                            .add(
                                egui::DragValue::new(&mut coords.turn)
                                    .range(-180.0..=180.0)
                                    .speed(0.5)
                                    .suffix("°"),
                            )
                            .changed();

                        ui.label("zoom");
                        edited |= ui
                            .add(
                                egui::DragValue::new(&mut coords.zoom)
                                    .range(0.0..=1.0)
                                    .speed(0.005),
                            )
                            .changed();

                        ui.label("x");
                        edited |= ui
                            .add(
                                egui::DragValue::new(&mut coords.x)
                                    .range(-4.0..=4.0)
                                    .speed(0.01)
                                    .suffix("m"),
                            )
                            .changed();

                        ui.label("y");
                        edited |= ui
                            .add(
                                egui::DragValue::new(&mut coords.y)
                                    .range(-4.0..=4.0)
                                    .speed(0.01)
                                    .suffix("m"),
                            )
                            .changed();

                        if ui.small_button("Zero").clicked() {
                            coords = CameraCoords::default();
                            edited = true;
                        }
                    });
                    if edited {
                        let clamped = coords.clamped();
                        preview.set_camera_coords(clamped);
                        state.set_camera(clamped);
                    }
                }
            });
    });

    // Bottom status / diagnostics pill.
    if loading_message.is_some() || !diagnostics.is_empty() {
        let bottom_height = if modals.diagnostics_open { 160.0 } else { 36.0 };
        let bottom_rect = egui::Rect::from_min_max(
            egui::pos2(
                inner_rect.min.x,
                (inner_rect.max.y - bottom_height).max(inner_rect.min.y),
            ),
            inner_rect.max,
        );
        ui.scope_builder(egui::UiBuilder::new().max_rect(bottom_rect), |ui| {
            ui.with_layout(egui::Layout::bottom_up(egui::Align::LEFT), |ui| {
                egui::Frame::window(ui.style())
                    .fill(egui::Color32::from_rgba_unmultiplied(18, 22, 28, 216))
                    .inner_margin(egui::Margin::symmetric(8, 5))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            if let Some(msg) = loading_message {
                                ui.spinner();
                                ui.small(msg);
                            }
                            if !diagnostics.is_empty() {
                                let label = format!(
                                    "{} archive diagnostic{}",
                                    diagnostics.len(),
                                    if diagnostics.len() == 1 { "" } else { "s" }
                                );
                                if ui.small_button(label).clicked() {
                                    modals.diagnostics_open = !modals.diagnostics_open;
                                }
                            }
                        });
                        if modals.diagnostics_open && !diagnostics.is_empty() {
                            egui::ScrollArea::vertical()
                                .id_salt("viewport_diagnostics_scroll")
                                .max_height(110.0)
                                .show(ui, |ui| {
                                    for line in diagnostics {
                                        ui.small(line.as_str());
                                    }
                                });
                        }
                    });
            });
        });
    }

    scene_changed
}

/// Draws the URL Import/Export, Save `.look`, and Export Mod `.zip` modal windows.
///
/// Returns `(state_changed, url_imported, status_update)`.
#[allow(clippy::too_many_arguments)]
pub fn show_modals(
    ctx: &egui::Context,
    install: Option<&Arc<Install>>,
    catalog: Option<&DesignerCatalog>,
    npcs: &[Npc],
    state: &mut DesignerState,
    modals: &mut ModalsState,
) -> (bool, bool, Option<String>) {
    let mut state_changed = false;
    let mut url_imported = false;
    let mut status_update = None;

    if modals.url_modal_open {
        let mut open = modals.url_modal_open;
        let current_url = state.to_url();
        let current_query = state.to_query_string();

        egui::Window::new("URL Import and Export")
            .open(&mut open)
            .collapsible(false)
            .default_width(640.0)
            .show(ctx, |ui| {
                ui.label("Current Outfit Designer URL");
                let mut url_ro = current_url.clone();
                ui.add(
                    egui::TextEdit::multiline(&mut url_ro)
                        .desired_rows(2)
                        .desired_width(f32::INFINITY),
                );
                ui.horizontal(|ui| {
                    if ui.button("Copy URL").clicked() {
                        ui.ctx().copy_text(current_url.clone());
                        modals.url_feedback = Some("Copied full URL to clipboard.".to_string());
                    }
                    if ui.button("Copy Query String").clicked() {
                        ui.ctx().copy_text(current_query.clone());
                        modals.url_feedback = Some("Copied query string to clipboard.".to_string());
                    }
                });

                ui.separator();
                ui.label(
                    "Paste a Jedipedia-format URL, a query string, or .look file text to import.",
                );
                ui.add(
                    egui::TextEdit::multiline(&mut modals.url_input)
                        .desired_rows(4)
                        .desired_width(f32::INFINITY),
                );
                ui.horizontal(|ui| {
                    if ui.button("Import URL or Query").clicked() {
                        let input = modals.url_input.trim().to_string();
                        if input.is_empty() {
                            modals.url_feedback =
                                Some("Paste a URL or query string first.".to_string());
                        } else {
                            state.import_url(&input);
                            state_changed = true;
                            url_imported = true;
                            modals.url_feedback = Some("Imported URL state.".to_string());
                        }
                    }
                    if ui.button("Import .look Text").clicked() {
                        let input = modals.url_input.clone();
                        match state.apply_look_text(&input) {
                            Ok(()) => {
                                state_changed = true;
                                modals.url_feedback =
                                    Some("Applied .look slots to outfit.".to_string());
                            }
                            Err(e) => {
                                modals.url_feedback =
                                    Some(format!("Could not parse .look text: {e}"));
                            }
                        }
                    }
                    if ui.button("Refresh from Current").clicked() {
                        modals.url_input = current_url;
                        modals.url_feedback = None;
                    }
                });

                if let Some(msg) = &modals.url_feedback {
                    ui.small(msg.as_str());
                }
            });
        modals.url_modal_open = open;
    }

    if modals.look_modal_open {
        let mut open = modals.look_modal_open;
        let class_id =
            catalog.and_then(|c| c.class_id(state.displayed_query().origin.background_key()));
        let body_type = body_code_for_state(state);
        let look_record = state.to_look_record_with(
            Some(modals.look_key.trim()).filter(|s| !s.is_empty()),
            Some(body_type),
            |_, item_id| {
                catalog
                    .and_then(|cat| cat.item_appearance(item_id, class_id))
                    .and_then(|app| app.slot.as_ref().map(|s| s.model))
            },
        );
        let mut preview_text = look_record.write();

        egui::Window::new("Save .look File")
            .open(&mut open)
            .collapsible(false)
            .default_width(560.0)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label("Key");
                    ui.text_edit_singleline(&mut modals.look_key);
                });
                ui.horizontal(|ui| {
                    ui.label("File");
                    ui.add(egui::TextEdit::singleline(&mut modals.look_path).desired_width(420.0));
                });
                ui.label("Generated .look text");
                ui.add(
                    egui::TextEdit::multiline(&mut preview_text)
                        .desired_rows(8)
                        .desired_width(f32::INFINITY),
                );
                ui.horizontal(|ui| {
                    if ui.button("Write .look").clicked() {
                        let path = PathBuf::from(modals.look_path.trim());
                        if let Some(parent) = path.parent()
                            && !parent.as_os_str().is_empty()
                        {
                            let _ = std::fs::create_dir_all(parent);
                        }
                        match std::fs::write(&path, &preview_text) {
                            Ok(()) => {
                                let msg = format!("Wrote {}", path.display());
                                modals.look_feedback = Some(msg.clone());
                                status_update = Some(msg);
                            }
                            Err(e) => {
                                modals.look_feedback = Some(format!("{}: {e}", path.display()));
                            }
                        }
                    }
                    if ui.button("Copy Text").clicked() {
                        ui.ctx().copy_text(preview_text.clone());
                        modals.look_feedback = Some("Copied .look text to clipboard.".to_string());
                    }
                });
                if let Some(msg) = &modals.look_feedback {
                    ui.small(msg.as_str());
                }
            });
        modals.look_modal_open = open;
    }

    if modals.mod_modal_open {
        let mut open = modals.mod_modal_open;
        let mut write_zip = false;
        let mut stage_now = false;

        egui::Window::new("Export SWTOR Mod Manager .zip")
            .open(&mut open)
            .collapsible(false)
            .default_width(640.0)
            .show(ctx, |ui| {
                ui.label("Mod Name");
                ui.text_edit_singleline(&mut modals.save_name);
                ui.label("Destination Folder (SWTOR Mod Manager folder)");
                ui.text_edit_singleline(&mut modals.save_dir);

                if modals.mods_dir != modals.save_dir {
                    modals.mods_dir = modals.save_dir.clone();
                    modals.mods_listed = manager::zips(Path::new(&modals.save_dir));
                }

                ui.separator();
                ui.strong("Stage Designer Outfit onto Target NPC Record");
                ui.horizontal(|ui| {
                    ui.label("Filter NPC");
                    ui.add(
                        egui::TextEdit::singleline(&mut modals.target_npc_filter)
                            .hint_text("Type npp. name")
                            .desired_width(260.0),
                    );
                    if let Some(OutfitBase::Npc(npc_id)) = state.query().outfit.base
                        && let Some(cat) = catalog
                        && let Some(c_npc) = cat.npc(npc_id)
                        && ui.small_button("Use Active NPC").clicked()
                    {
                        modals.target_npc_filter = c_npc.fqn.clone();
                        modals.selected_target_npc = npcs.iter().position(|n| n.name == c_npc.fqn);
                    }
                });

                let filter_lower = modals.target_npc_filter.trim().to_ascii_lowercase();
                let matching_npcs: Vec<usize> = npcs
                    .iter()
                    .enumerate()
                    .filter(|(_, npc)| {
                        filter_lower.is_empty()
                            || npc.name.to_ascii_lowercase().contains(&filter_lower)
                    })
                    .take(100)
                    .map(|(idx, _)| idx)
                    .collect();

                if let Some(sel) = modals.selected_target_npc
                    && let Some(npc) = npcs.get(sel)
                {
                    ui.small(format!("Target: {}", npc.name));
                } else if let Some(&first) = matching_npcs.first() {
                    modals.selected_target_npc = Some(first);
                }

                egui::ScrollArea::vertical()
                    .id_salt("mod_target_npc_list")
                    .max_height(100.0)
                    .show(ui, |ui| {
                        for idx in matching_npcs {
                            let npc = &npcs[idx];
                            if ui
                                .selectable_label(
                                    modals.selected_target_npc == Some(idx),
                                    npc.name.as_str(),
                                )
                                .clicked()
                            {
                                modals.selected_target_npc = Some(idx);
                            }
                        }
                    });

                let can_stage =
                    install.is_some() && catalog.is_some() && modals.selected_target_npc.is_some();
                if ui
                    .add_enabled(can_stage, egui::Button::new("Stage Outfit onto Target NPC"))
                    .clicked()
                {
                    stage_now = true;
                }

                ui.separator();
                let staged_count = modals.pending.len();
                ui.horizontal(|ui| {
                    ui.label(format!(
                        "{staged_count} staged NPC record{}",
                        if staged_count == 1 { "" } else { "s" }
                    ));
                    if ui
                        .add_enabled(staged_count > 0, egui::Button::new("Drop All"))
                        .clicked()
                    {
                        modals.pending.clear();
                    }
                });

                let mut remove_key = None;
                for name in modals.pending.keys() {
                    ui.horizontal(|ui| {
                        ui.small(name.as_str());
                        if ui.small_button("×").clicked() {
                            remove_key = Some(name.clone());
                        }
                    });
                }
                if let Some(k) = remove_key {
                    modals.pending.remove(&k);
                }

                let would_be = zip_file_name(modals.save_name.trim());
                ui.small(format!(
                    "{} .zip file{} already in folder (will write {would_be})",
                    modals.mods_listed.len(),
                    if modals.mods_listed.len() == 1 {
                        ""
                    } else {
                        "s"
                    }
                ));

                if ui
                    .add_enabled(staged_count > 0, egui::Button::new("Write Mod .zip"))
                    .clicked()
                {
                    write_zip = true;
                }

                for line in &modals.written {
                    ui.small(line.as_str());
                }
            });

        modals.mod_modal_open = open;

        if stage_now
            && let (Some(inst), Some(cat), Some(idx)) =
                (install, catalog, modals.selected_target_npc)
            && let Some(npc) = npcs.get(idx)
        {
            match stage_designer_onto_npc(inst, cat, state, npc) {
                Ok((payload, note)) => {
                    modals.pending.insert(npc.name.clone(), payload);
                    status_update = Some(note);
                }
                Err(err) => {
                    status_update = Some(format!("{}: {err}", npc.name));
                }
            }
        }

        if !open {
            if let Err(e) = settings::remember(&modals.save_dir) {
                status_update = Some(e);
            }
        } else if write_zip && !modals.pending.is_empty() {
            let trimmed_name = modals.save_name.trim();
            let mod_name = if trimmed_name.is_empty() {
                "Custom Outfit".to_string()
            } else {
                trimmed_name.to_string()
            };
            let mod_pkg = Mod {
                name: mod_name,
                description: Some("Restyled in the OpenHero Outfit Designer".into()),
                nodes: modals
                    .pending
                    .iter()
                    .map(|(npc, payload)| Node {
                        npc: npc.clone(),
                        payload: payload.clone(),
                    })
                    .collect(),
            };
            match mod_pkg.write(Path::new(&modals.save_dir)) {
                Ok(path) => {
                    modals.mods_listed = manager::zips(Path::new(&modals.save_dir));
                    modals.written.push(format!(
                        "{}: {} NPC{}",
                        path.display(),
                        mod_pkg.nodes.len(),
                        if mod_pkg.nodes.len() == 1 { "" } else { "s" }
                    ));
                    let msg = match settings::remember(&modals.save_dir) {
                        Ok(()) => format!("Wrote {}", path.display()),
                        Err(e) => format!("Wrote {} ({e})", path.display()),
                    };
                    status_update = Some(msg);
                }
                Err(e) => {
                    status_update = Some(e);
                }
            }
        }
    }

    (state_changed, url_imported, status_update)
}

/// Patches `npc`'s GOM payload with the Designer's effective armor slots and hues,
/// writes the live `look-preview.txt`, and returns the updated payload bytes.
fn stage_designer_onto_npc(
    install: &Install,
    catalog: &DesignerCatalog,
    state: &DesignerState,
    npc: &Npc,
) -> Result<(Vec<u8>, String), String> {
    let mut payload = npc.payload(install)?;
    let eff = state.effective_outfit();
    let class_id = catalog.class_id(state.displayed_query().origin.background_key());
    let req = looktool::scene::assembly_request_from_state_with_catalog(Some(catalog), state);
    let resolved_outfit = swtor_world::assembly::assemble_outfit(install, catalog, &req).ok();
    let mut applied_slots = 0usize;

    for slot in OutfitSlot::ARMOR_SLOTS {
        let eff_slot = eff.slot(slot);
        if eff_slot.hidden {
            continue;
        }
        let Some(item_id) = eff_slot.item_id else {
            continue;
        };
        let Some(app) = catalog.item_appearance(item_id, class_id) else {
            continue;
        };
        let Some(ref slot_rec) = app.slot else {
            continue;
        };
        let app_name = slot.app_slot_name();
        let Some(slot_num) = record::slot_number(app_name) else {
            continue;
        };
        let Some(existing) = record::slot(&payload, slot_num) else {
            continue;
        };
        if existing.extra {
            continue;
        }

        let resolved_color = resolved_outfit
            .as_ref()
            .and_then(|r| r.slots.iter().find(|p| p.app_slot == app_name))
            .map(|p| &p.color);

        let hues = if let Some(color) = resolved_color {
            match (color.primary_hue, color.secondary_hue) {
                (Some(p), Some(s)) => Hues::Set(p, s),
                (Some(p), None) => Hues::Set(p, existing.hues.get(1).copied().unwrap_or(p)),
                (None, Some(s)) => Hues::Set(existing.hues.first().copied().unwrap_or(s), s),
                (None, None) => Hues::Keep,
            }
        } else {
            // Fallback preserving natural/colorScheme/existing half when a channel is disabled.
            let base_cs = app
                .color_scheme
                .and_then(|id| catalog.colorschemes.get(id))
                .and_then(|cs| cs.slot(app_name).or_else(|| cs.slot("chest")));
            let mut pri = base_cs
                .and_then(|s| s.primary)
                .or_else(|| existing.hues.first().copied());
            let mut sec = base_cs
                .and_then(|s| s.secondary)
                .or_else(|| existing.hues.get(1).copied());
            if let Some(dye_id) = eff_slot.dye_id
                && let Some(def) = catalog.color_def_for_item_or_id(dye_id)
                && let Some(cs_id) = def.armor_scheme
                && let Some(cs) = catalog.colorschemes.get(cs_id)
                && let Some(slot_cs) = cs.slot(app_name).or_else(|| cs.slot("chest"))
            {
                if !def.disable_primary
                    && let Some(p) = slot_cs.primary
                {
                    pri = Some(p);
                }
                if !def.disable_secondary
                    && let Some(s) = slot_cs.secondary
                {
                    sec = Some(s);
                }
            }
            match (pri, sec) {
                (Some(p), Some(s)) => Hues::Set(p, s),
                (Some(p), None) => Hues::Set(p, p),
                (None, Some(s)) => Hues::Set(s, s),
                (None, None) => Hues::Keep,
            }
        };

        let edit = Edit {
            model: slot_rec.model,
            material: slot_rec.material,
            attachments: slot_rec.attachments.clone(),
            hues,
        };
        if let Ok(updated) = record::set(&payload, &existing, &edit) {
            payload = updated;
            applied_slots += 1;
        }
    }

    let mut note = format!("Staged {} ({applied_slots} armor slots)", npc.name);
    if let Ok(preview_path) = preview::write(&npc.name, &payload) {
        note.push_str(&format!("; preview at {}", preview_path.display()));
    }
    Ok((payload, note))
}

fn body_code_for_state(state: &DesignerState) -> &'static str {
    let q = state.displayed_query();
    let idx = q
        .look
        .first()
        .copied()
        .unwrap_or(2)
        .saturating_sub(1)
        .min(3) as usize;
    match q.gender {
        Gender::Female => ["bfs", "bfn", "bfa", "bfb"][idx],
        Gender::Male => ["bms", "bmn", "bma", "bmf"][idx],
    }
}
