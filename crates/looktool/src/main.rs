//! `openhero-look`: offline SWTOR Outfit Designer and Character Viewer.
//!
//! Reads local SWTOR `.tor` archives via `tor_vfs::Install`, indexes outfits,
//! items, sets, dyes, crystals, tunings, and NPCs via `DesignerCatalog`,
//! renders skinned characters in OpenGL 3.3 Core / GLES 3.00, supports
//! bi-directional Jedipedia-format URL import/export, `.look` saving, and
//! SWTOR Mod Manager `.zip` export.

mod ui_browser;
mod ui_modals;
mod ui_sliders;
mod ui_slots;

use std::path::PathBuf;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::sync::Arc;

use eframe::egui;
use swtor_world::designer_catalog::DesignerCatalog;
use swtor_world::materials::Library;
use tor_vfs::Install;

use looktool::designer_state::{DesignerState, EffectiveOutfit, OutfitBase};
use looktool::gl::Preview;
use looktool::npcs::{self, Npc};
use looktool::scene;
use looktool::url::{Gender, OriginSlug, ScenePreset, SpeciesSlug, WeaponStance};

use crate::ui_browser::{
    BrowserIndex, ThumbnailManager, build_npc_preset, build_set_preset, show_browser_panel,
};
use crate::ui_modals::{ModalsState, show_designer_toolbar, show_modals, show_viewport_overlay};
use crate::ui_sliders::show_sliders_panel;
use crate::ui_slots::show_slots_panel;

/// Picks the display the window runs on. Native Wayland on this machine can
/// drop parts of the 3D view, so XWayland is preferred unless
/// `OPENHERO_LOOK_WAYLAND=1` is set.
fn choose_display() {
    let keep_wayland = std::env::var_os("OPENHERO_LOOK_WAYLAND").is_some_and(|value| {
        !matches!(
            value.to_string_lossy().trim().to_ascii_lowercase().as_str(),
            "0" | "off" | "false" | "no"
        )
    });
    if keep_wayland || std::env::var_os("DISPLAY").is_none() {
        return;
    }
    // Safety: called at startup before any background threads read environment variables.
    unsafe { std::env::remove_var("WAYLAND_DISPLAY") };
}

struct CliArgs {
    show_help: bool,
    url: Option<String>,
    look_path: Option<PathBuf>,
}

fn parse_cli_args() -> CliArgs {
    let mut out = CliArgs {
        show_help: false,
        url: None,
        look_path: None,
    };
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-h" | "--help" => {
                out.show_help = true;
                return out;
            }
            "--url" => {
                if let Some(val) = args.next() {
                    out.url = Some(val);
                }
            }
            "--look" => {
                if let Some(val) = args.next() {
                    out.look_path = Some(PathBuf::from(val));
                }
            }
            _ if arg.starts_with("--url=") => {
                out.url = Some(arg["--url=".len()..].to_string());
            }
            _ if arg.starts_with("--look=") => {
                out.look_path = Some(PathBuf::from(&arg["--look=".len()..]));
            }
            _ if !arg.starts_with('-') => {
                if out.look_path.is_none()
                    && arg.to_ascii_lowercase().ends_with(".look")
                    && std::path::Path::new(&arg).is_file()
                {
                    out.look_path = Some(PathBuf::from(arg));
                } else if out.url.is_none() {
                    out.url = Some(arg);
                }
            }
            _ => {}
        }
    }
    out
}

fn print_help() {
    println!(
        "openhero-look — Offline SWTOR Outfit Designer and Character Viewer

Usage:
  openhero-look [OPTIONS] [URL_OR_QUERY]

Options:
  -h, --help                Print this help text and exit
      --url <URL_OR_QUERY>  Load a Jedipedia-format Outfit Designer URL or query string
      --look <PATH.look>    Load an OpenHero .look file at startup

Environment Variables:
  OPENHERO_GAME_DIR         Path to the Star Wars: The Old Republic install directory
  OPENHERO_OVERRIDE         Optional override directory for modded files
  OPENHERO_NPC              Optional npp.* record name to open automatically on startup
  OPENHERO_SHOT             Optional .ppm path to save a screenshot once the scene renders
  OPENHERO_LOOK_WAYLAND=1   Keep native Wayland instead of preferring XWayland"
    );
}

fn main() -> Result<(), eframe::Error> {
    let cli = parse_cli_args();
    if cli.show_help {
        print_help();
        return Ok(());
    }

    choose_display();
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1360.0, 860.0])
            .with_title("OpenHero Outfit Designer"),
        ..Default::default()
    };
    eframe::run_native(
        "OpenHero Outfit Designer",
        options,
        Box::new(move |cc| Ok(Box::new(DesignerApp::new(cc, cli)))),
    )
}

enum LoadMsg {
    Progress(String),
    Ready {
        install: Arc<Install>,
        catalog: Arc<DesignerCatalog>,
        npcs: Vec<Npc>,
        browser_index: BrowserIndex,
    },
    Error(String),
}

#[derive(Debug, Clone, PartialEq)]
struct SceneFingerprint {
    origin: OriginSlug,
    species: SpeciesSlug,
    gender: Gender,
    look: Vec<u16>,
    effective: EffectiveOutfit,
    wearer: Option<String>,
    compare: bool,
    stance: Option<WeaponStance>,
}

struct DesignerApp {
    dir: String,
    install: Option<Arc<Install>>,
    catalog: Option<Arc<DesignerCatalog>>,
    npcs: Vec<Npc>,
    library: Library,
    preview: Preview,
    state: DesignerState,
    browser_index: BrowserIndex,
    thumb_mgr: ThumbnailManager,
    modals: ModalsState,
    sliders_open: bool,
    loading_rx: Option<Receiver<LoadMsg>>,
    loading_message: Option<String>,
    status: String,
    diagnostics: Vec<String>,
    last_scene_key: Option<SceneFingerprint>,
    scene_built: bool,
    has_cli_override: bool,
    npc_applied: bool,
    random_counter: u64,
    shot_frames: u32,
    shot_asked: bool,
}

impl DesignerApp {
    fn new(cc: &eframe::CreationContext<'_>, cli: CliArgs) -> Self {
        let mut status = String::new();
        let mut has_cli_override = false;
        let mut state = match cli.url {
            Some(ref url) => {
                has_cli_override = true;
                DesignerState::from_url(url)
            }
            None => DesignerState::new(),
        };

        if let Some(ref look_path) = cli.look_path {
            match std::fs::read_to_string(look_path) {
                Ok(text) => match fmt_swtor::appearance::parse(&text) {
                    Ok(record) => {
                        has_cli_override = true;
                        if cli.url.is_some() {
                            state.apply_look_record(&record);
                        } else {
                            state = DesignerState::from_look_record(&record);
                        }
                    }
                    Err(e) => {
                        status = format!("{}: {e}", look_path.display());
                    }
                },
                Err(e) => {
                    status = format!("{}: {e}", look_path.display());
                }
            }
        }

        let dir = Install::find()
            .map(|path| path.display().to_string())
            .unwrap_or_default();

        let mut browser_index = BrowserIndex::default();
        browser_index.sync_from_query(state.query());

        let preview = Preview::new();
        preview.set_scene_preset(state.query().scene.unwrap_or(ScenePreset::Hangar));
        preview.set_weapon_stance(state.query().stance.unwrap_or(WeaponStance::Drawn));
        if let Some(cam) = state.query().camera {
            preview.set_camera_coords(cam);
        }

        let mut app = Self {
            dir,
            install: None,
            catalog: None,
            npcs: Vec::new(),
            library: Library::default(),
            preview,
            state,
            browser_index,
            thumb_mgr: ThumbnailManager::new(),
            modals: ModalsState::new(),
            sliders_open: true,
            loading_rx: None,
            loading_message: None,
            status,
            diagnostics: Vec::new(),
            last_scene_key: None,
            scene_built: false,
            has_cli_override,
            npc_applied: false,
            random_counter: 0,
            shot_frames: 0,
            shot_asked: false,
        };

        if app.dir.is_empty() {
            if app.status.is_empty() {
                app.status =
                    "No install found. Set OPENHERO_GAME_DIR or enter the game folder above."
                        .to_string();
            }
        } else {
            app.start_open_install(&cc.egui_ctx);
        }
        app
    }

    fn start_open_install(&mut self, ctx: &egui::Context) {
        let root = if self.dir.trim().is_empty() {
            Install::find()
        } else {
            Some(PathBuf::from(self.dir.trim()))
        };
        let Some(root) = root else {
            self.status =
                "No install found. Set OPENHERO_GAME_DIR or enter the game folder above."
                    .to_string();
            return;
        };
        self.dir = root.display().to_string();
        self.loading_message = Some("Opening SWTOR archives...".to_string());
        self.status = "Loading SWTOR install in background...".to_string();
        self.diagnostics.clear();
        self.last_scene_key = None;
        self.scene_built = false;

        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(LoadMsg::Progress("Opening SWTOR archives...".to_string()));
            let install = match Install::open(&root) {
                Ok(inst) => Arc::new(inst),
                Err(e) => {
                    let _ = tx.send(LoadMsg::Error(format!("{}: {e}", root.display())));
                    return;
                }
            };

            let _ = tx.send(LoadMsg::Progress(
                "Scanning offline GOM catalog (sets, items, dyes, NPCs)...".to_string(),
            ));
            let catalog = match DesignerCatalog::load(&install) {
                Ok(cat) => Arc::new(cat),
                Err(e) => {
                    let _ = tx.send(LoadMsg::Error(format!("Catalog error: {e}")));
                    return;
                }
            };

            let _ = tx.send(LoadMsg::Progress("Indexing NPC records...".to_string()));
            let npcs = npcs::index(&install);
            let browser_index = BrowserIndex::from_catalog(&catalog);

            let _ = tx.send(LoadMsg::Ready {
                install,
                catalog,
                npcs,
                browser_index,
            });
        });

        self.loading_rx = Some(rx);
        ctx.request_repaint();
    }

    fn poll_loading(&mut self, ctx: &egui::Context) {
        let Some(rx) = self.loading_rx.take() else {
            return;
        };
        let mut keep = true;
        loop {
            match rx.try_recv() {
                Ok(LoadMsg::Progress(msg)) => {
                    self.loading_message = Some(msg);
                    ctx.request_repaint();
                }
                Ok(LoadMsg::Ready {
                    install,
                    catalog,
                    npcs,
                    mut browser_index,
                }) => {
                    browser_index.sync_from_query(self.state.query());
                    self.thumb_mgr.reset_for_install(Arc::clone(&install));
                    self.install = Some(install);
                    self.catalog = Some(catalog);
                    self.npcs = npcs;
                    self.browser_index = browser_index;
                    self.loading_message = None;
                    self.apply_startup_npc_or_base();
                    self.status = self.catalog_summary();
                    self.last_scene_key = None;
                    keep = false;
                    break;
                }
                Ok(LoadMsg::Error(err)) => {
                    self.loading_message = None;
                    self.status = err;
                    keep = false;
                    break;
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    self.loading_message = None;
                    keep = false;
                    break;
                }
            }
        }
        if keep {
            self.loading_rx = Some(rx);
            ctx.request_repaint();
        }
    }

    fn catalog_summary(&self) -> String {
        let Some(cat) = &self.catalog else {
            return String::new();
        };
        format!(
            "{} sets, {} items, {} dyes, {} crystals, {} NPCs",
            cat.sets.len(),
            cat.items.len(),
            cat.dyes.len(),
            cat.crystals.len(),
            self.npcs.len()
        )
    }

    fn apply_startup_npc_or_base(&mut self) {
        let Some(cat) = self.catalog.as_ref().map(Arc::clone) else {
            return;
        };

        if !self.npc_applied
            && !self.has_cli_override
            && let Ok(npc_name) = std::env::var("OPENHERO_NPC")
        {
            self.npc_applied = true;
            if let Some(&npc_id) = cat.npc_by_name.get(&npc_name) {
                let preset = build_npc_preset(&cat, npc_id);
                self.state.apply_npc(npc_id, Some(preset));
                self.state.set_wearer(Some("npc".to_string()));
                self.state.commit_as_original();
                self.modals.target_npc_filter = npc_name.clone();
                self.modals.selected_target_npc =
                    self.npcs.iter().position(|n| n.name == npc_name);
                return;
            } else {
                self.diagnostics
                    .push(format!("OPENHERO_NPC '{npc_name}' not found in catalog"));
            }
        }

        self.sync_base_preset_from_catalog(&cat);
    }

    fn sync_base_preset_from_catalog(&mut self, cat: &DesignerCatalog) {
        match self.state.query().outfit.base {
            Some(OutfitBase::Set(set_id)) => {
                self.state
                    .set_base_preset(build_set_preset(cat, set_id));
            }
            Some(OutfitBase::Npc(npc_id)) => {
                self.state
                    .set_base_preset(build_npc_preset(cat, npc_id));
            }
            None => {}
        }
    }

    fn sync_viewport_from_state(&mut self) {
        self.preview
            .set_scene_preset(self.state.query().scene.unwrap_or(ScenePreset::Hangar));
        self.preview
            .set_weapon_stance(self.state.query().stance.unwrap_or(WeaponStance::Drawn));
        self.preview
            .set_camera_coords(self.state.query().effective_camera());
    }

    fn scene_fingerprint(&self) -> SceneFingerprint {
        let q = self.state.displayed_query();
        SceneFingerprint {
            origin: q.origin,
            species: q.species,
            gender: q.gender,
            look: q.look.clone(),
            effective: self.state.effective_outfit(),
            wearer: q.wearer.clone(),
            compare: self.state.query().compare,
            stance: self.state.query().stance,
        }
    }

    fn rebuild_scene_if_needed(&mut self, ctx: &egui::Context) {
        let (Some(install), Some(catalog)) = (&self.install, &self.catalog) else {
            return;
        };
        let key = self.scene_fingerprint();
        if self.last_scene_key.as_ref() == Some(&key) {
            return;
        }
        self.last_scene_key = Some(key);

        match scene::build_designer(install, catalog, &mut self.library, &self.state) {
            Ok(designer_scene) => {
                self.diagnostics = designer_scene.diagnostics.clone();
                self.preview.set_designer_scene(&designer_scene);
                self.scene_built = true;
                ctx.request_repaint();
            }
            Err(err) => {
                self.diagnostics = vec![format!("Scene assembly failed: {err}")];
                self.status = format!("Scene error: {err}");
            }
        }
    }

    fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        let typing = ctx.egui_wants_keyboard_input();
        let (undo, redo, reset_cam) = ctx.input(|i| {
            let ctrl = i.modifiers.command || i.modifiers.ctrl;
            let undo = ctrl && !i.modifiers.shift && i.key_pressed(egui::Key::Z);
            let redo = (ctrl && i.key_pressed(egui::Key::Y))
                || (ctrl && i.modifiers.shift && i.key_pressed(egui::Key::Z));
            let reset = !typing && i.key_pressed(egui::Key::R);
            (undo, redo, reset)
        });
        if undo && self.state.undo() {
            if let Some(cat) = self.catalog.as_ref().map(Arc::clone) {
                self.sync_base_preset_from_catalog(&cat);
            }
            self.browser_index.invalidate_filter();
            self.sync_viewport_from_state();
            ctx.request_repaint();
        }
        if redo && self.state.redo() {
            if let Some(cat) = self.catalog.as_ref().map(Arc::clone) {
                self.sync_base_preset_from_catalog(&cat);
            }
            self.browser_index.invalidate_filter();
            self.sync_viewport_from_state();
            ctx.request_repaint();
        }
        if reset_cam {
            self.preview.reset_view();
            self.state.reset_camera();
            ctx.request_repaint();
        }
    }

    /// `OPENHERO_SHOT=<file.ppm>` captures a screenshot once the designer scene has rendered.
    fn shoot(&mut self, ui: &mut egui::Ui) {
        let Some(path) = std::env::var_os("OPENHERO_SHOT") else {
            return;
        };
        ui.ctx().request_repaint();
        self.shot_frames += 1;
        if self.shot_frames < 30 || self.shot_asked || !self.scene_built {
            return;
        }
        self.shot_asked = true;
        let path = PathBuf::from(path);
        ui.ctx()
            .request_screenshot(move |image: Arc<egui::ColorImage>| {
                let [width, height] = image.size;
                let mut bytes = format!("P6\n{width} {height}\n255\n").into_bytes();
                for pixel in &image.pixels {
                    let [red, green, blue, _] = pixel.to_array();
                    bytes.extend_from_slice(&[red, green, blue]);
                }
                match std::fs::write(&path, &bytes) {
                    Ok(()) => eprintln!("shot: {} ({width}x{height})", path.display()),
                    Err(e) => eprintln!("shot: {}: {e}", path.display()),
                }
            });
    }
}

impl eframe::App for DesignerApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.poll_loading(&ctx);
        self.thumb_mgr.poll(&ctx);
        self.handle_shortcuts(&ctx);

        // Top toolbar: install path + Open + identity + Undo/Redo + Compare + modals.
        let mut reopen = false;
        egui::Panel::top("designer_top").show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.heading("OpenHero Outfit Designer");
                ui.separator();
                ui.label("Install");
                ui.add(egui::TextEdit::singleline(&mut self.dir).desired_width(420.0));
                if ui.button("Open").clicked() {
                    reopen = true;
                }
                if self.loading_rx.is_some() {
                    ui.spinner();
                }
                if !self.status.is_empty() {
                    ui.separator();
                    ui.add(egui::Label::new(egui::RichText::new(&self.status).small()).truncate());
                }
            });

            let toolbar_changed = show_designer_toolbar(
                ui,
                self.catalog.as_deref(),
                &mut self.state,
                &mut self.modals,
                &mut self.random_counter,
            );
            if toolbar_changed {
                if let Some(cat) = self.catalog.as_ref().map(Arc::clone) {
                    self.sync_base_preset_from_catalog(&cat);
                }
                self.browser_index.invalidate_filter();
                self.sync_viewport_from_state();
            }
        });

        if reopen {
            self.start_open_install(&ctx);
        }

        // Left and right sidebars collapse cleanly in Focus mode.
        let focus_mode = self.state.query().focus;
        if !focus_mode {
            egui::Panel::left("designer_left")
                .resizable(true)
                .default_size(340.0)
                .show(ui, |ui| {
                    egui::ScrollArea::vertical()
                        .id_salt("left_column_scroll")
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            show_sliders_panel(
                                ui,
                                self.catalog.as_deref(),
                                &mut self.state,
                                &mut self.sliders_open,
                                &mut self.random_counter,
                            );
                            ui.separator();
                            show_slots_panel(
                                ui,
                                self.catalog.as_deref(),
                                &mut self.thumb_mgr,
                                &mut self.state,
                            );
                        });
                });

            egui::Panel::right("designer_right")
                .resizable(true)
                .default_size(390.0)
                .show(ui, |ui| {
                    show_browser_panel(
                        ui,
                        self.catalog.as_deref(),
                        &mut self.browser_index,
                        &mut self.thumb_mgr,
                        &mut self.state,
                    );
                });
        }

        // Center viewport: interactive GL canvas + overlay HUD.
        egui::CentralPanel::default().show(ui, |ui| {
            if let Some(err) = self.preview.error() {
                ui.colored_label(ui.visuals().error_fg_color, err);
                return;
            }
            let size = egui::vec2(
                ui.available_width().max(120.0),
                ui.available_height().max(160.0),
            );
            let response = looktool::gl::show(ui, &self.preview, size);
            let scrolled = response.hovered() && ui.input(|i| i.smooth_scroll_delta.y != 0.0);
            if response.dragged() || response.double_clicked() || scrolled {
                self.state.set_camera(self.preview.camera_coords());
                ctx.request_repaint();
            }

            let _stance_changed = show_viewport_overlay(
                ui,
                response.rect,
                &self.preview,
                &mut self.state,
                &mut self.modals,
                self.loading_message.as_deref(),
                &self.diagnostics,
            );
        });

        let (modal_changed, url_imported, status_update) = show_modals(
            &ctx,
            self.install.as_ref(),
            self.catalog.as_deref(),
            &self.npcs,
            &mut self.state,
            &mut self.modals,
        );
        if modal_changed {
            if let Some(cat) = self.catalog.as_ref().map(Arc::clone) {
                self.sync_base_preset_from_catalog(&cat);
            }
            self.browser_index.invalidate_filter();
        }
        if url_imported {
            self.browser_index.sync_from_query(self.state.query());
            self.sync_viewport_from_state();
        }
        if let Some(msg) = status_update {
            self.status = msg;
        }

        self.rebuild_scene_if_needed(&ctx);
        self.shoot(ui);
    }
}
