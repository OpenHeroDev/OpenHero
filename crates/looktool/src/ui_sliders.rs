//! Left-column Appearance Sliders panel for the Outfit Designer.
//!
//! Resolves the active `(origin, species, gender)` `pcs.*` customization
//! options via `chrBackgroundTablePrototype`, exposes only variable sliders
//! (`count > 1`) for the selected body type and head, and provides 1-based
//! integer readouts, `<` `>` steppers, sliders, and per-slider lock toggles.

use eframe::egui;
use fmt_swtor::gom::outfits::find_background;
use swtor_world::designer_catalog::DesignerCatalog;
use swtor_world::pcs::{Draft, SLIDER_ORDER};

use looktool::designer_state::DesignerState;
use looktool::url::Gender;

/// One active customization slider resolved for the current character.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActiveSlider {
    /// Zero-based position inside `DesignerQuery::look` (`0` = body, `1` = head, `2..` = variable sliders).
    pub look_index: usize,
    /// Canonical `pcs` slot identifier (`body`, `head`, `age`, `complexion`, etc.).
    pub slot: String,
    /// Localized or fallback human-readable label shown in the UI.
    pub label: String,
    /// Current 1-based slider value clamped to `1..=count`.
    pub value: u16,
    /// Total number of choices offered for this slider.
    pub count: u16,
}

/// Resolves the active `count > 1` sliders for the character currently displayed by `state`.
pub fn resolve_active_sliders(
    catalog: Option<&DesignerCatalog>,
    state: &DesignerState,
) -> Vec<ActiveSlider> {
    let Some(catalog) = catalog else {
        return Vec::new();
    };
    let query = state.displayed_query();
    let origin_key = query.origin.background_key();
    let species_key = query.species.background_species(query.origin);
    let Some(bg_row) = find_background(&catalog.backgrounds, origin_key, species_key) else {
        return Vec::new();
    };
    let pcs_id = match query.gender {
        Gender::Male => bg_row.male_pcs,
        Gender::Female => bg_row.female_pcs,
    };
    let Some(sliders) = pcs_id.and_then(|id| catalog.pcs_sliders.get(&id)) else {
        return Vec::new();
    };

    let mut draft = Draft::new(sliders.clone());
    let body_req = query.look.first().copied().unwrap_or(2).max(1);
    let body_count = sliders.bodies.len().min(u16::MAX as usize) as u16;
    if body_count > 0 {
        draft.set("body", body_req.saturating_sub(1) as usize);
    }

    let head_req = query.look.get(1).copied().unwrap_or(1).max(1);
    let head_count = draft
        .body()
        .map_or(0, |b| b.heads.len())
        .min(u16::MAX as usize) as u16;
    if head_count > 0 {
        draft.set("head", head_req.saturating_sub(1) as usize);
    }

    let mut out = Vec::new();
    if body_count > 1 {
        out.push(ActiveSlider {
            look_index: 0,
            slot: "body".to_string(),
            label: slider_label(catalog, sliders, "body"),
            value: body_req.clamp(1, body_count),
            count: body_count,
        });
    }
    if head_count > 1 {
        out.push(ActiveSlider {
            look_index: 1,
            slot: "head".to_string(),
            label: slider_label(catalog, sliders, "head"),
            value: head_req.clamp(1, head_count),
            count: head_count,
        });
    }

    let head_id = draft.head_id();
    let mut var_idx = 0usize;
    for slot_name in SLIDER_ORDER {
        let count = sliders.offered(slot_name, head_id).len();
        if count <= 1 {
            continue;
        }
        let count_u16 = count.min(u16::MAX as usize) as u16;
        let requested = query.look.get(2 + var_idx).copied().unwrap_or(1).max(1);
        out.push(ActiveSlider {
            look_index: 2 + var_idx,
            slot: slot_name.to_string(),
            label: slider_label(catalog, sliders, slot_name),
            value: requested.clamp(1, count_u16),
            count: count_u16,
        });
        var_idx += 1;
    }

    out
}

/// Returns the ordered choice counts for every active slider so randomization can sample valid ranges.
pub fn active_slider_counts(
    catalog: Option<&DesignerCatalog>,
    state: &DesignerState,
) -> Vec<u16> {
    let Some(catalog) = catalog else {
        return Vec::new();
    };
    let query = state.displayed_query();
    let origin_key = query.origin.background_key();
    let species_key = query.species.background_species(query.origin);
    let Some(bg_row) = find_background(&catalog.backgrounds, origin_key, species_key) else {
        return Vec::new();
    };
    let pcs_id = match query.gender {
        Gender::Male => bg_row.male_pcs,
        Gender::Female => bg_row.female_pcs,
    };
    let Some(sliders) = pcs_id.and_then(|id| catalog.pcs_sliders.get(&id)) else {
        return Vec::new();
    };

    let mut draft = Draft::new(sliders.clone());
    let body_req = query.look.first().copied().unwrap_or(2).max(1);
    draft.set("body", body_req.saturating_sub(1) as usize);
    let head_req = query.look.get(1).copied().unwrap_or(1).max(1);
    draft.set("head", head_req.saturating_sub(1) as usize);

    let body_count = sliders.bodies.len().clamp(1, u16::MAX as usize) as u16;
    let head_count = draft
        .body()
        .map_or(1, |b| b.heads.len().max(1))
        .min(u16::MAX as usize) as u16;

    let mut counts = vec![body_count, head_count];
    let head_id = draft.head_id();
    for slot_name in SLIDER_ORDER {
        let count = sliders.offered(slot_name, head_id).len();
        if count > 1 {
            counts.push(count.min(u16::MAX as usize) as u16);
        }
    }
    counts
}

fn slider_label(
    catalog: &DesignerCatalog,
    sliders: &swtor_world::pcs::Sliders,
    slot: &str,
) -> String {
    if let Some(&str_id) = sliders.names.get(slot)
        && let Some(text) = catalog
            .strings
            .pcs
            .get(&str_id)
            .or_else(|| catalog.strings.pcs.get(&(str_id << 32)))
        && !text.trim().is_empty()
    {
        return text.trim().to_string();
    }
    match slot {
        "body" => "Body Type".to_string(),
        "head" => "Head".to_string(),
        "age" => "Scars".to_string(),
        "complexion" => "Complexion".to_string(),
        "eyecolor" => "Eye Color".to_string(),
        "facehair" => "Facial Hair".to_string(),
        "facepaint" => "Cosmetics".to_string(),
        "hair" => "Hair".to_string(),
        "haircolor" => "Hair Color".to_string(),
        "skincolor" => "Skin Color".to_string(),
        other => other.to_string(),
    }
}

/// Draws the collapsible Appearance Sliders panel in the left column and returns true if the look changed.
pub fn show_sliders_panel(
    ui: &mut egui::Ui,
    catalog: Option<&DesignerCatalog>,
    state: &mut DesignerState,
    open: &mut bool,
    random_counter: &mut u64,
) -> bool {
    let mut changed = false;
    let compare_active = state.query().compare;
    let header_title = if *open {
        "Appearance Sliders"
    } else {
        "Appearance Sliders (collapsed)"
    };

    ui.horizontal(|ui| {
        let toggle_label = if *open { "▼" } else { "▶" };
        if ui.small_button(toggle_label).clicked() {
            *open = !*open;
        }
        if ui
            .selectable_label(false, egui::RichText::new(header_title).strong())
            .clicked()
        {
            *open = !*open;
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let counts = active_slider_counts(catalog, state);
            if ui
                .add_enabled(
                    !compare_active && !counts.is_empty(),
                    egui::Button::new("Randomize").small(),
                )
                .on_hover_text("Randomizes all unlocked appearance sliders.")
                .clicked()
            {
                *random_counter = random_counter.wrapping_add(1);
                let seed = 0x517C_C1B7_2722_0A95_u64 ^ (*random_counter).wrapping_mul(0x9E37_79B9);
                state.randomize_look(&counts, seed);
                changed = true;
            }
        });
    });

    if !*open {
        return changed;
    }

    if catalog.is_none() {
        ui.label("Loading species sliders from the game install...");
        return changed;
    }

    let sliders = resolve_active_sliders(catalog, state);
    if sliders.is_empty() {
        ui.label("No variable customization sliders were found for this species and gender.");
        return changed;
    }

    if compare_active {
        ui.small("Compare mode shows the original look. Disable Compare to edit sliders.");
    }

    ui.add_enabled_ui(!compare_active, |ui| {
        for slider in sliders {
            ui.horizontal(|ui| {
                let mut locked = state.is_slider_locked(slider.look_index);
                if ui
                    .checkbox(&mut locked, "")
                    .on_hover_text("Locks this slider during randomization.")
                    .changed()
                {
                    state.set_slider_locked(slider.look_index, locked);
                }

                ui.add_sized(
                    [92.0, 18.0],
                    egui::Label::new(slider.label.as_str()).truncate(),
                );

                if ui.small_button("<").clicked() {
                    let prev = if slider.value <= 1 {
                        slider.count
                    } else {
                        slider.value - 1
                    };
                    state.set_look_slider(slider.look_index, prev, slider.count);
                    changed = true;
                }

                let mut val = slider.value;
                let resp = ui.add(
                    egui::Slider::new(&mut val, 1..=slider.count)
                        .show_value(false)
                        .step_by(1.0),
                );
                if resp.changed() {
                    state.set_look_slider(slider.look_index, val, slider.count);
                    changed = true;
                }

                if ui.small_button(">").clicked() {
                    let next = if slider.value >= slider.count {
                        1
                    } else {
                        slider.value + 1
                    };
                    state.set_look_slider(slider.look_index, next, slider.count);
                    changed = true;
                }

                ui.monospace(format!("{:>2}/{}", slider.value, slider.count));
            });
        }
    });

    changed
}
