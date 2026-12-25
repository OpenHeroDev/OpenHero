//! `OPENHERO_MOD_DEV=1` file-mtime hot reload for mod UI files.
//!
//! When `OPENHERO_MOD_DEV=1` is set, [`ModHotReloadState`] polls watched
//! `.menu.txt`, `.lua`, and custom `.swf` files at 2 Hz. When a file's mtime
//! changes on disk, it unmounts the affected custom menu, invalidates its
//! `FA-15` custom movie/asset overlay entry, re-parses the definition, and
//! remounts it in place without restarting the viewer.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use bevy::prelude::*;
use flash_hud::HudThread;
use flash_hud::custom_menu::{CustomMenuState, MenuSpec};
use flash_hud::menu_text::parse_menu_text;

use super::{Overlay, WindowRegistry};

const DEFAULT_POLL_INTERVAL: Duration = Duration::from_millis(500);

/// Returns `true` when `OPENHERO_MOD_DEV=1` (or `true`) is set in the environment.
pub(crate) fn mod_dev_enabled() -> bool {
    std::env::var_os("OPENHERO_MOD_DEV").is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true"))
}

/// Kind of mod UI file tracked by [`ModHotReloadState`].
#[allow(dead_code)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum WatchedModAssetKind {
    MenuText {
        menu_id: Option<String>,
    },
    LuaScript {
        mod_id: String,
        menu_ids: Vec<String>,
    },
    CustomSwf {
        overlay_name: String,
        menu_id: Option<String>,
    },
}

#[derive(Debug, Clone)]
struct WatchedModFile {
    path: PathBuf,
    kind: WatchedModAssetKind,
    last_modified: Option<SystemTime>,
}

/// Reload action produced when a watched file's modification time advances.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ReloadAction {
    MenuText {
        path: PathBuf,
        menu_id: Option<String>,
    },
    LuaScript {
        path: PathBuf,
        mod_id: String,
        menu_ids: Vec<String>,
    },
    CustomSwf {
        path: PathBuf,
        overlay_name: String,
        menu_id: Option<String>,
    },
}

/// Bevy resource tracking mod UI files for `OPENHERO_MOD_DEV=1` hot reload.
#[derive(Resource, Debug)]
pub(crate) struct ModHotReloadState {
    pub(crate) enabled: bool,
    poll_interval: Duration,
    last_poll: Option<Instant>,
    watched: Vec<WatchedModFile>,
    pub(crate) pending_lua_reloads: Vec<PathBuf>,
    pub(crate) last_error: Option<String>,
}

impl Default for ModHotReloadState {
    fn default() -> Self {
        Self::new(mod_dev_enabled())
    }
}

impl ModHotReloadState {
    pub(crate) fn new(enabled: bool) -> Self {
        Self {
            enabled,
            poll_interval: DEFAULT_POLL_INTERVAL,
            last_poll: None,
            watched: Vec::new(),
            pending_lua_reloads: Vec::new(),
            last_error: None,
        }
    }

    #[allow(dead_code)]
    pub(crate) fn watch_menu_text(&mut self, path: PathBuf, menu_id: Option<String>) {
        self.upsert_watch(path, WatchedModAssetKind::MenuText { menu_id });
    }

    #[allow(dead_code)]
    pub(crate) fn watch_lua_script(
        &mut self,
        path: PathBuf,
        mod_id: impl Into<String>,
        menu_ids: Vec<String>,
    ) {
        self.upsert_watch(
            path,
            WatchedModAssetKind::LuaScript {
                mod_id: mod_id.into(),
                menu_ids,
            },
        );
    }

    #[allow(dead_code)]
    pub(crate) fn watch_custom_swf(
        &mut self,
        path: PathBuf,
        overlay_name: impl Into<String>,
        menu_id: Option<String>,
    ) {
        self.upsert_watch(
            path,
            WatchedModAssetKind::CustomSwf {
                overlay_name: overlay_name.into(),
                menu_id,
            },
        );
    }

    /// Scans the `mods_dir` packages that are on for `ui_menus` (`.menu.txt`), `scripts/*.lua`,
    /// and `files/*.swf` / `files/*.gfx` assets.
    pub(crate) fn discover_mod_packages(&mut self, mods_dir: &Path) {
        let profile = tor_vfs::profile::default_path()
            .map(|p| tor_vfs::profile::Profile::load(&p).0)
            .unwrap_or_default();
        for pkg in tor_vfs::package::scan(mods_dir, &profile).packages {
            for rel_menu in &pkg.manifest.ui_menus {
                let path = pkg.dir.join(rel_menu);
                if path.is_file() {
                    self.watch_menu_text(path, None);
                }
            }
            let scripts_dir = pkg.dir.join("scripts");
            if let Ok(entries) = std::fs::read_dir(&scripts_dir) {
                for entry in entries.flatten() {
                    let path = entry.path();
                    if path.extension().is_some_and(|e| e == "lua") {
                        self.watch_lua_script(path, pkg.id(), Vec::new());
                    }
                }
            }
            let files_dir = pkg.dir.join("files");
            self.discover_swf_files(&files_dir, &files_dir);
        }
    }

    fn discover_swf_files(&mut self, root_dir: &Path, dir: &Path) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                self.discover_swf_files(root_dir, &path);
            } else if path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("swf") || e.eq_ignore_ascii_case("gfx"))
            {
                let rel = path
                    .strip_prefix(root_dir)
                    .ok()
                    .map(|p| p.to_string_lossy().replace('\\', "/"))
                    .filter(|s| !s.is_empty())
                    .or_else(|| path.file_name().map(|n| n.to_string_lossy().into_owned()));
                if let Some(name) = rel {
                    self.watch_custom_swf(path, name, None);
                }
            }
        }
    }

    fn upsert_watch(&mut self, path: PathBuf, kind: WatchedModAssetKind) {
        let mtime = file_mtime(&path);
        if let Some(existing) = self.watched.iter_mut().find(|w| w.path == path) {
            existing.kind = kind;
            existing.last_modified = mtime;
            return;
        }
        self.watched.push(WatchedModFile {
            path,
            kind,
            last_modified: mtime,
        });
    }

    /// Checks watched files for mtime changes when `poll_interval` has elapsed.
    pub(crate) fn poll_changes(&mut self, now: Instant) -> Vec<ReloadAction> {
        if !self.enabled {
            return Vec::new();
        }
        if let Some(last) = self.last_poll
            && now.duration_since(last) < self.poll_interval
        {
            return Vec::new();
        }
        self.last_poll = Some(now);

        let mut actions = Vec::new();
        for entry in &self.watched {
            let current = file_mtime(&entry.path);
            if current.is_some() && current != entry.last_modified {
                match &entry.kind {
                    WatchedModAssetKind::MenuText { menu_id } => {
                        actions.push(ReloadAction::MenuText {
                            path: entry.path.clone(),
                            menu_id: menu_id.clone(),
                        });
                    }
                    WatchedModAssetKind::LuaScript { mod_id, menu_ids } => {
                        actions.push(ReloadAction::LuaScript {
                            path: entry.path.clone(),
                            mod_id: mod_id.clone(),
                            menu_ids: menu_ids.clone(),
                        });
                    }
                    WatchedModAssetKind::CustomSwf {
                        overlay_name,
                        menu_id,
                    } => {
                        actions.push(ReloadAction::CustomSwf {
                            path: entry.path.clone(),
                            overlay_name: overlay_name.clone(),
                            menu_id: menu_id.clone(),
                        });
                    }
                }
            }
        }
        actions
    }

    /// Applies reload actions: unmounts affected menus, invalidates `FA-15`
    /// custom asset overlays, re-parses `.menu.txt` / `.swf` bytes, and
    /// remounts open menus in place.
    pub(crate) fn apply_reloads(
        &mut self,
        thread: &HudThread,
        registry: &mut WindowRegistry,
        actions: Vec<ReloadAction>,
    ) {
        for action in actions {
            match action {
                ReloadAction::MenuText { path, menu_id } => {
                    match reload_menu_text(&path, menu_id.as_deref(), thread, registry) {
                        Ok((resolved_id, mtime)) => {
                            if let Some(entry) = self.watched.iter_mut().find(|w| w.path == path) {
                                if let Some(m) = mtime {
                                    entry.last_modified = Some(m);
                                }
                                if let WatchedModAssetKind::MenuText { menu_id } = &mut entry.kind {
                                    *menu_id = Some(resolved_id);
                                }
                            }
                            self.last_error = None;
                        }
                        Err(err) => {
                            warn!("mod hot reload: failed to reload {}: {err}", path.display());
                            self.last_error = Some(err);
                        }
                    }
                }
                ReloadAction::CustomSwf {
                    path,
                    overlay_name,
                    menu_id,
                } => {
                    match reload_custom_swf(
                        &path,
                        &overlay_name,
                        menu_id.as_deref(),
                        thread,
                        registry,
                    ) {
                        Ok(mtime) => {
                            if let Some(entry) = self.watched.iter_mut().find(|w| w.path == path)
                                && let Some(m) = mtime
                            {
                                entry.last_modified = Some(m);
                            }
                            self.last_error = None;
                        }
                        Err(err) => {
                            warn!("mod hot reload: failed to reload {}: {err}", path.display());
                            self.last_error = Some(err);
                        }
                    }
                }
                ReloadAction::LuaScript {
                    path,
                    mod_id,
                    menu_ids,
                } => {
                    if let Some(entry) = self.watched.iter_mut().find(|w| w.path == path)
                        && let Some(m) = file_mtime(&path)
                    {
                        entry.last_modified = Some(m);
                    }
                    for id in &menu_ids {
                        thread.unmount_custom_menu(id.as_str());
                    }
                    info!(
                        "mod hot reload: queued Lua script {} (mod `{mod_id}`) for reload",
                        path.display()
                    );
                    self.pending_lua_reloads.push(path);
                }
            }
        }
    }
}

fn reload_menu_text(
    path: &Path,
    previous_menu_id: Option<&str>,
    thread: &HudThread,
    registry: &mut WindowRegistry,
) -> Result<(String, Option<SystemTime>), String> {
    let mtime = file_mtime(path);
    let text = std::fs::read_to_string(path)
        .map_err(|e| format!("cannot read `{}`: {e}", path.display()))?;
    let spec: MenuSpec = parse_menu_text(&text).map_err(|e| e.to_string())?;
    spec.validate().map_err(|e| e.to_string())?;
    let new_id = spec.id.clone();
    if let Some(prev) = previous_menu_id
        && prev != new_id
    {
        thread.unmount_custom_menu(prev);
    }
    thread.unmount_custom_menu(&new_id);
    let was_open = update_registry_for_menu_text(previous_menu_id, &spec, registry);

    if was_open {
        thread.open_custom_menu(spec);
    }
    info!(
        "mod hot reload: reloaded `.menu.txt` `{new_id}` (remounted={was_open}) from {}",
        path.display()
    );
    Ok((new_id, mtime))
}

fn update_registry_for_menu_text(
    previous_menu_id: Option<&str>,
    spec: &MenuSpec,
    registry: &mut WindowRegistry,
) -> bool {
    let new_id = spec.id.as_str();
    let was_open = previous_menu_id
        .map(|id| registry.is_open(id))
        .unwrap_or(false)
        || registry.is_open(new_id);

    if let Some(prev) = previous_menu_id
        && prev != new_id
    {
        registry.unregister_custom_menu(prev);
    }
    registry.register_custom_menu(spec.clone(), true);
    if was_open {
        registry.set_custom_state(new_id, CustomMenuState::Mounted);
    } else {
        registry.set_custom_state(new_id, CustomMenuState::Registered);
    }
    was_open
}

fn reload_custom_swf(
    path: &Path,
    overlay_name: &str,
    menu_id: Option<&str>,
    thread: &HudThread,
    registry: &mut WindowRegistry,
) -> Result<Option<SystemTime>, String> {
    let mtime = file_mtime(path);
    let bytes =
        std::fs::read(path).map_err(|e| format!("cannot read `{}`: {e}", path.display()))?;
    let was_open = menu_id.is_some_and(|id| registry.is_open(id));

    if let Some(id) = menu_id {
        thread.unmount_custom_menu(id);
    }
    // Invalidate FA-15 custom movie overlay entry, then register updated bytes.
    thread.unregister_custom_movie(overlay_name);
    thread.register_custom_movie(overlay_name, Arc::new(bytes));
    if was_open {
        if let Some(id) = menu_id
            && let Some(spec) = registry.custom_spec(id).cloned()
        {
            thread.open_custom_menu(spec);
        }
    } else if let Some(id) = menu_id {
        registry.set_custom_state(id, CustomMenuState::Registered);
    }
    info!(
        "mod hot reload: invalidated and reloaded custom SWF `{overlay_name}` from {}",
        path.display()
    );
    Ok(mtime)
}

fn file_mtime(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).ok()?.modified().ok()
}

/// Bevy `Update` system polling watched mod UI files when `OPENHERO_MOD_DEV=1`.
pub(crate) fn poll_mod_hot_reload(
    mut state: ResMut<ModHotReloadState>,
    overlay: Option<ResMut<Overlay>>,
) {
    if !state.enabled {
        return;
    }
    let Some(mut overlay) = overlay else {
        return;
    };
    let actions = state.poll_changes(Instant::now());
    if !actions.is_empty() {
        let o = &mut *overlay;
        state.apply_reloads(&o.thread, &mut o.windows, actions);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_test_dir(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("openhero_hot_reload_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn detects_menu_text_swf_and_lua_mtime_changes() {
        let dir = temp_test_dir("mtime");
        let menu_path = dir.join("dps.menu.txt");
        let swf_path = dir.join("custom_widget.swf");
        let lua_path = dir.join("dps.lua");

        std::fs::write(&menu_path, "id dps\nsize 200 120\n").unwrap();
        std::fs::write(&swf_path, b"FWS\x0binitial").unwrap();
        std::fs::write(&lua_path, "ui.open_menu('dps')\n").unwrap();

        let mut state = ModHotReloadState::new(true);
        state.watch_menu_text(menu_path.clone(), Some("dps".to_string()));
        state.watch_custom_swf(
            swf_path.clone(),
            "custom_widget.swf",
            Some("dps".to_string()),
        );
        state.watch_lua_script(lua_path.clone(), "dps-mod", vec!["dps".to_string()]);

        let t0 = Instant::now();
        assert!(
            state.poll_changes(t0).is_empty(),
            "no change on initial poll"
        );

        // Advance mtimes on all three files.
        std::thread::sleep(Duration::from_millis(20));
        std::fs::write(&menu_path, "id dps\ntitle \"DPS v2\"\nsize 200 120\n").unwrap();
        std::fs::write(&swf_path, b"FWS\x0bupdated").unwrap();
        std::fs::write(&lua_path, "ui.open_menu('dps') -- v2\n").unwrap();

        let actions = state.poll_changes(t0 + Duration::from_secs(1));
        assert_eq!(actions.len(), 3);
        assert!(actions.iter().any(|a| matches!(
            a,
            ReloadAction::MenuText { menu_id: Some(id), .. } if id == "dps"
        )));
        assert!(actions.iter().any(|a| matches!(
            a,
            ReloadAction::CustomSwf { overlay_name, .. } if overlay_name == "custom_widget.swf"
        )));
        assert!(actions.iter().any(|a| matches!(
            a,
            ReloadAction::LuaScript { mod_id, .. } if mod_id == "dps-mod"
        )));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn discovers_mod_package_ui_menus_and_scripts() {
        let dir = temp_test_dir("discover");
        let pkg = dir.join("dps-mod");
        std::fs::create_dir_all(pkg.join("ui")).unwrap();
        std::fs::create_dir_all(pkg.join("scripts")).unwrap();
        std::fs::create_dir_all(pkg.join("files/nested")).unwrap();
        std::fs::write(
            pkg.join("addon.txt"),
            "id dps-mod\nui_menus = [\"ui/dps_meter.menu.txt\"]\n",
        )
        .unwrap();
        std::fs::write(
            pkg.join("ui/dps_meter.menu.txt"),
            "id dps_meter\nsize 300 200\n",
        )
        .unwrap();
        std::fs::write(pkg.join("scripts/main.lua"), "-- hello\n").unwrap();
        std::fs::write(pkg.join("files/nested/overlay.swf"), b"FWS").unwrap();

        let mut state = ModHotReloadState::new(true);
        state.discover_mod_packages(&dir);
        assert_eq!(state.watched.len(), 3);
        assert!(state.watched.iter().any(|w| matches!(
            &w.kind,
            WatchedModAssetKind::CustomSwf { overlay_name, .. } if overlay_name == "nested/overlay.swf"
        )));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn closed_menu_reload_resets_state_to_registered_not_hidden() {
        let mut reg = WindowRegistry::default();
        let initial = parse_menu_text("id closed_panel\ntitle \"Closed\"\nsize 240 160\n").unwrap();
        reg.register_custom_menu(initial, true);
        reg.set_custom_state("closed_panel", CustomMenuState::Hidden);

        let updated =
            parse_menu_text("id closed_panel\ntitle \"Updated\"\nsize 280 180\n").unwrap();
        let was_open = update_registry_for_menu_text(None, &updated, &mut reg);
        assert!(!was_open);
        assert_eq!(
            reg.custom_state("closed_panel"),
            Some(CustomMenuState::Registered),
            "closed menu reload must set Registered so next toggle calls open_custom_menu"
        );
    }

    #[test]
    fn failed_reload_does_not_advance_last_modified_and_retries() {
        let dir = temp_test_dir("retry");
        let menu_path = dir.join("retry.menu.txt");
        std::fs::write(&menu_path, "id retry_panel\nsize 200 120\n").unwrap();

        let mut state = ModHotReloadState::new(true);
        state.watch_menu_text(menu_path.clone(), Some("retry_panel".to_string()));
        let t0 = Instant::now();
        assert!(state.poll_changes(t0).is_empty());

        std::thread::sleep(Duration::from_millis(20));
        std::fs::write(&menu_path, "id retry_panel\nsize -10 120\n").unwrap();
        let actions = state.poll_changes(t0 + Duration::from_secs(1));
        assert_eq!(actions.len(), 1);

        let thread = HudThread::start(|| Err("headless".into()), 64, 64);
        let mut reg = WindowRegistry::default();
        state.apply_reloads(&thread, &mut reg, actions);
        assert!(state.last_error.is_some());

        // Because the reload failed, the next poll still sees the unapplied change and retries.
        let retry_actions = state.poll_changes(t0 + Duration::from_secs(2));
        assert_eq!(retry_actions.len(), 1);

        // Once the file is valid, apply_reloads commits last_modified and clears last_error.
        std::fs::write(&menu_path, "id retry_panel\nsize 220 140\n").unwrap();
        let ok_actions = state.poll_changes(t0 + Duration::from_secs(3));
        assert_eq!(ok_actions.len(), 1);
        state.apply_reloads(&thread, &mut reg, ok_actions);
        assert!(state.last_error.is_none());
        assert!(state.poll_changes(t0 + Duration::from_secs(4)).is_empty());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn menu_text_reload_updates_registry_and_clears_renamed_id() {
        let mut reg = WindowRegistry::default();
        let initial = parse_menu_text("id old_panel\ntitle \"Old\"\nsize 240 160\n").unwrap();
        reg.register_custom_menu(initial, true);
        reg.set_custom_state("old_panel", CustomMenuState::Mounted);
        assert!(reg.is_open("old_panel"));

        let renamed = parse_menu_text("id new_panel\ntitle \"New\"\nsize 300 200\n").unwrap();
        let was_open = update_registry_for_menu_text(Some("old_panel"), &renamed, &mut reg);
        assert!(was_open);
        assert!(reg.custom_spec("old_panel").is_none());
        assert!(!reg.is_open("old_panel"));
        assert!(reg.is_open("new_panel"));
        assert_eq!(reg.custom_spec("new_panel").unwrap().title, "New");
    }
}
