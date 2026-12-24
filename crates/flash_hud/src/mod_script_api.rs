//! Scripting host API and WIT/JSON envelopes for modded custom menus.
//!
//! This module provides [`ModUiHost`] and [`ModUiBridge`] for client-side Lua
//! (`crates/mod_lua`) and WebAssembly (`crates/mod_wasm`) mods to register,
//! open, close, patch, and handle events from custom Flash menus under strict
//! per-callback instruction and memory budgets.

use std::collections::{BTreeMap, VecDeque};
use std::fmt;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::Value;
use crate::custom_menu::{CustomMenuEvent, CustomMenuEventKind, MenuPatch, MenuSpec};

/// Versioned WIT interface identifier for `openhero-mod-sdk`.
pub const OPENHERO_MOD_UI_WIT_VERSION: &str = "openhero-mod-sdk/ui@0.1.0";

/// Default per-callback instruction limit for Lua/WASM UI event handlers.
pub const DEFAULT_MAX_INSTRUCTIONS: u64 = 100_000;

/// Default per-callback heap allocation limit (4 MiB) for UI event handlers.
pub const DEFAULT_MAX_MEMORY_BYTES: usize = 4 * 1024 * 1024;

/// Maximum queued host commands before backpressure rejects new writes.
pub const MAX_PENDING_COMMANDS: usize = 1024;

/// Maximum buffered script notices before oldest entries are dropped.
pub const MAX_NOTICES: usize = 1024;

/// Per-callback execution budget enforced on mod UI event handlers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScriptBudget {
    pub max_instructions: u64,
    pub max_memory_bytes: usize,
}

impl Default for ScriptBudget {
    fn default() -> Self {
        Self {
            max_instructions: DEFAULT_MAX_INSTRUCTIONS,
            max_memory_bytes: DEFAULT_MAX_MEMORY_BYTES,
        }
    }
}

/// Live accounting state for one callback invocation.
#[derive(Debug, Clone)]
pub struct BudgetTracker {
    budget: ScriptBudget,
    instructions_used: u64,
    current_memory_bytes: usize,
    peak_memory_bytes: usize,
}

impl BudgetTracker {
    /// Creates a new tracker bounded by `budget`.
    pub fn new(budget: ScriptBudget) -> Self {
        Self {
            budget,
            instructions_used: 0,
            current_memory_bytes: 0,
            peak_memory_bytes: 0,
        }
    }

    /// Charges `count` VM instructions, returning an error if the budget is exceeded.
    pub fn consume_instructions(&mut self, count: u64) -> Result<(), ModScriptError> {
        let next = self.instructions_used.saturating_add(count);
        if next > self.budget.max_instructions {
            return Err(ModScriptError::InstructionBudgetExceeded {
                used: next,
                limit: self.budget.max_instructions,
            });
        }
        self.instructions_used = next;
        Ok(())
    }

    /// Records `bytes` of heap allocation, returning an error if the memory cap is exceeded.
    pub fn alloc_bytes(&mut self, bytes: usize) -> Result<(), ModScriptError> {
        let next = self.current_memory_bytes.saturating_add(bytes);
        if next > self.budget.max_memory_bytes {
            return Err(ModScriptError::MemoryBudgetExceeded {
                used: next,
                limit: self.budget.max_memory_bytes,
            });
        }
        self.current_memory_bytes = next;
        if next > self.peak_memory_bytes {
            self.peak_memory_bytes = next;
        }
        Ok(())
    }

    /// Releases `bytes` of tracked heap memory.
    pub fn free_bytes(&mut self, bytes: usize) {
        self.current_memory_bytes = self.current_memory_bytes.saturating_sub(bytes);
    }

    pub fn instructions_used(&self) -> u64 {
        self.instructions_used
    }

    pub fn remaining_instructions(&self) -> u64 {
        self.budget
            .max_instructions
            .saturating_sub(self.instructions_used)
    }

    pub fn current_memory_bytes(&self) -> usize {
        self.current_memory_bytes
    }

    pub fn peak_memory_bytes(&self) -> usize {
        self.peak_memory_bytes
    }

    pub fn remaining_memory_bytes(&self) -> usize {
        self.budget
            .max_memory_bytes
            .saturating_sub(self.current_memory_bytes)
    }
}

/// Errors returned by [`ModUiHost`] / [`ModUiBridge`] operations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModScriptError {
    InvalidMenuSpec(String),
    MenuNotFound(String),
    PermissionDenied { menu_id: String, mod_id: String },
    QueueFull,
    InstructionBudgetExceeded { used: u64, limit: u64 },
    MemoryBudgetExceeded { used: usize, limit: usize },
    SerializationError(String),
    CallbackError(String),
}

impl fmt::Display for ModScriptError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidMenuSpec(msg) => write!(f, "invalid menu spec: {msg}"),
            Self::MenuNotFound(id) => write!(f, "menu `{id}` is not registered"),
            Self::PermissionDenied { menu_id, mod_id } => {
                write!(f, "mod `{mod_id}` does not own menu `{menu_id}`")
            }
            Self::QueueFull => write!(f, "mod UI command queue is full"),
            Self::InstructionBudgetExceeded { used, limit } => {
                write!(f, "instruction budget exceeded ({used} > {limit})")
            }
            Self::MemoryBudgetExceeded { used, limit } => {
                write!(f, "memory budget exceeded ({used} > {limit} bytes)")
            }
            Self::SerializationError(msg) => write!(f, "serialization error: {msg}"),
            Self::CallbackError(msg) => write!(f, "callback error: {msg}"),
        }
    }
}

impl std::error::Error for ModScriptError {}

/// Non-fatal diagnostic emitted when a mod callback hits a budget or runtime error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModScriptNotice {
    BudgetExceeded {
        mod_id: String,
        menu_id: String,
        reason: String,
    },
    CallbackFailed {
        mod_id: String,
        menu_id: String,
        reason: String,
    },
}

/// Outbound commands produced by [`ModUiBridge`] for `HudThread` / `WindowRegistry`.
#[derive(Debug, Clone, PartialEq)]
pub enum UiHostCommand {
    RegisterMenu {
        mod_id: String,
        spec: MenuSpec,
    },
    OpenMenu {
        mod_id: String,
        menu_id: String,
        spec: MenuSpec,
    },
    CloseMenu {
        mod_id: String,
        menu_id: String,
    },
    PatchMenu {
        mod_id: String,
        menu_id: String,
        patches: Vec<MenuPatch>,
    },
    UnmountMenu {
        mod_id: String,
        menu_id: String,
    },
}

/// Host trait implemented by scripting bridges (`ui.register_menu`, etc.).
pub trait ModUiHost {
    fn register_menu(&mut self, mod_id: &str, spec: MenuSpec) -> Result<(), ModScriptError>;
    fn open_menu(&mut self, mod_id: &str, id: &str) -> Result<(), ModScriptError>;
    fn close_menu(&mut self, mod_id: &str, id: &str) -> Result<(), ModScriptError>;
    fn patch_menu(
        &mut self,
        mod_id: &str,
        id: &str,
        patches: Vec<MenuPatch>,
    ) -> Result<(), ModScriptError>;
    fn on_menu_event(
        &mut self,
        mod_id: &str,
        id: &str,
        callback: MenuEventCallback,
    ) -> Result<(), ModScriptError>;
}

/// Callback invoked when a [`CustomMenuEvent`] arrives for a mod-owned menu.
///
/// The callback receives the event, a mutable [`BudgetTracker`] to charge VM
/// instructions/allocations, and a `&mut dyn ModUiHost` handle so it can call
/// `patch_menu`, `open_menu`, or `close_menu` in response.
pub type MenuEventCallback = Arc<
    dyn Fn(&CustomMenuEvent, &mut BudgetTracker, &mut dyn ModUiHost) -> Result<(), ModScriptError>
        + Send
        + Sync,
>;

struct RegisteredModMenu {
    owner_mod_id: String,
    spec: MenuSpec,
    open: bool,
    budget: ScriptBudget,
    callbacks: Vec<MenuEventCallback>,
}

/// In-process bridge connecting Lua/WASM scripting runtimes to `HudThread`.
#[derive(Default)]
pub struct ModUiBridge {
    menus: BTreeMap<String, RegisteredModMenu>,
    pending_commands: VecDeque<UiHostCommand>,
    notices: VecDeque<ModScriptNotice>,
    default_budget: ScriptBudget,
}

impl ModUiBridge {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_default_budget(default_budget: ScriptBudget) -> Self {
        Self {
            default_budget,
            ..Self::default()
        }
    }

    /// Sets a custom [`ScriptBudget`] for callbacks on `menu_id`.
    pub fn set_menu_budget(
        &mut self,
        mod_id: &str,
        menu_id: &str,
        budget: ScriptBudget,
    ) -> Result<(), ModScriptError> {
        let entry = self.get_owned_mut(mod_id, menu_id)?;
        entry.budget = budget;
        Ok(())
    }

    /// Unregisters `menu_id` and queues an unmount command.
    pub fn unregister_menu(&mut self, mod_id: &str, menu_id: &str) -> Result<(), ModScriptError> {
        let _ = self.get_owned_mut(mod_id, menu_id)?;
        if self.pending_commands.len() >= MAX_PENDING_COMMANDS {
            return Err(ModScriptError::QueueFull);
        }
        self.menus.remove(menu_id);
        self.push_command(UiHostCommand::UnmountMenu {
            mod_id: mod_id.to_string(),
            menu_id: menu_id.to_string(),
        })
    }

    /// Returns whether `menu_id` is currently marked open in the bridge.
    pub fn is_menu_open(&self, menu_id: &str) -> bool {
        self.menus.get(menu_id).is_some_and(|m| m.open)
    }

    /// Returns the registered [`MenuSpec`] for `menu_id`, if any.
    pub fn menu_spec(&self, menu_id: &str) -> Option<&MenuSpec> {
        self.menus.get(menu_id).map(|m| &m.spec)
    }

    /// Drains pending outbound commands to forward to `HudThread` / `WindowRegistry`.
    pub fn drain_commands(&mut self) -> Vec<UiHostCommand> {
        self.pending_commands.drain(..).collect()
    }

    /// Drains non-fatal script notices (such as budget overruns).
    pub fn drain_notices(&mut self) -> Vec<ModScriptNotice> {
        self.notices.drain(..).collect()
    }

    /// Dispatches an inbound [`CustomMenuEvent`] to all callbacks registered on
    /// `event.menu_id`, enforcing each menu's [`ScriptBudget`].
    pub fn dispatch_event(&mut self, event: &CustomMenuEvent) -> Vec<ModScriptNotice> {
        let Some(entry) = self.menus.get(&event.menu_id) else {
            return Vec::new();
        };
        let owner = entry.owner_mod_id.clone();
        let budget = entry.budget;
        let callbacks = entry.callbacks.clone();

        if matches!(event.kind, CustomMenuEventKind::Close)
            && let Some(entry_mut) = self.menus.get_mut(&event.menu_id)
        {
            entry_mut.open = false;
        }

        let mut emitted = Vec::new();
        for cb in callbacks {
            let mut tracker = BudgetTracker::new(budget);
            if let Err(err) = cb(event, &mut tracker, self) {
                let notice = match err {
                    ModScriptError::InstructionBudgetExceeded { .. }
                    | ModScriptError::MemoryBudgetExceeded { .. } => {
                        ModScriptNotice::BudgetExceeded {
                            mod_id: owner.clone(),
                            menu_id: event.menu_id.clone(),
                            reason: err.to_string(),
                        }
                    }
                    other => ModScriptNotice::CallbackFailed {
                        mod_id: owner.clone(),
                        menu_id: event.menu_id.clone(),
                        reason: other.to_string(),
                    },
                };
                while self.notices.len() >= MAX_NOTICES {
                    self.notices.pop_front();
                }
                self.notices.push_back(notice.clone());
                emitted.push(notice);
            }
        }
        emitted
    }

    /// Executes a serialized [`WitUiEnvelope<WitUiCommand>`] JSON payload.
    pub fn execute_wit_command_json(&mut self, json: &str) -> Result<(), ModScriptError> {
        let env: WitUiEnvelope<WitUiCommand> = serde_json::from_str(json)
            .map_err(|e| ModScriptError::SerializationError(e.to_string()))?;
        if env.wit_version != OPENHERO_MOD_UI_WIT_VERSION {
            return Err(ModScriptError::SerializationError(format!(
                "unsupported WIT version `{}` (expected `{OPENHERO_MOD_UI_WIT_VERSION}`)",
                env.wit_version
            )));
        }
        match env.payload {
            WitUiCommand::RegisterMenu { spec } => self.register_menu(&env.mod_id, spec),
            WitUiCommand::OpenMenu { menu_id } => self.open_menu(&env.mod_id, &menu_id),
            WitUiCommand::CloseMenu { menu_id } => self.close_menu(&env.mod_id, &menu_id),
            WitUiCommand::PatchMenu { menu_id, patches } => {
                self.patch_menu(&env.mod_id, &menu_id, patches)
            }
            WitUiCommand::UnmountMenu { menu_id } => self.unregister_menu(&env.mod_id, &menu_id),
        }
    }

    fn get_owned_mut(
        &mut self,
        mod_id: &str,
        menu_id: &str,
    ) -> Result<&mut RegisteredModMenu, ModScriptError> {
        let entry = self
            .menus
            .get_mut(menu_id)
            .ok_or_else(|| ModScriptError::MenuNotFound(menu_id.to_string()))?;
        if entry.owner_mod_id != mod_id {
            return Err(ModScriptError::PermissionDenied {
                menu_id: menu_id.to_string(),
                mod_id: mod_id.to_string(),
            });
        }
        Ok(entry)
    }

    fn push_command(&mut self, cmd: UiHostCommand) -> Result<(), ModScriptError> {
        if self.pending_commands.len() >= MAX_PENDING_COMMANDS {
            return Err(ModScriptError::QueueFull);
        }
        self.pending_commands.push_back(cmd);
        Ok(())
    }
}

impl ModUiHost for ModUiBridge {
    fn register_menu(&mut self, mod_id: &str, spec: MenuSpec) -> Result<(), ModScriptError> {
        spec.validate()
            .map_err(|e| ModScriptError::InvalidMenuSpec(e.to_string()))?;
        if let Some(existing) = self.menus.get(&spec.id)
            && existing.owner_mod_id != mod_id
        {
            return Err(ModScriptError::PermissionDenied {
                menu_id: spec.id,
                mod_id: mod_id.to_string(),
            });
        }
        if self.pending_commands.len() >= MAX_PENDING_COMMANDS {
            return Err(ModScriptError::QueueFull);
        }
        let menu_id = spec.id.clone();
        self.menus.insert(
            menu_id,
            RegisteredModMenu {
                owner_mod_id: mod_id.to_string(),
                spec: spec.clone(),
                open: false,
                budget: self.default_budget,
                callbacks: Vec::new(),
            },
        );
        self.push_command(UiHostCommand::RegisterMenu {
            mod_id: mod_id.to_string(),
            spec,
        })
    }

    fn open_menu(&mut self, mod_id: &str, id: &str) -> Result<(), ModScriptError> {
        if self.pending_commands.len() >= MAX_PENDING_COMMANDS {
            return Err(ModScriptError::QueueFull);
        }
        let entry = self.get_owned_mut(mod_id, id)?;
        entry.open = true;
        let spec = entry.spec.clone();
        self.push_command(UiHostCommand::OpenMenu {
            mod_id: mod_id.to_string(),
            menu_id: id.to_string(),
            spec,
        })
    }

    fn close_menu(&mut self, mod_id: &str, id: &str) -> Result<(), ModScriptError> {
        if self.pending_commands.len() >= MAX_PENDING_COMMANDS {
            return Err(ModScriptError::QueueFull);
        }
        let entry = self.get_owned_mut(mod_id, id)?;
        entry.open = false;
        self.push_command(UiHostCommand::CloseMenu {
            mod_id: mod_id.to_string(),
            menu_id: id.to_string(),
        })
    }

    fn patch_menu(
        &mut self,
        mod_id: &str,
        id: &str,
        patches: Vec<MenuPatch>,
    ) -> Result<(), ModScriptError> {
        for patch in &patches {
            match patch {
                MenuPatch::SetImage { image_url, .. } => {
                    if crate::custom_menu::has_path_traversal(image_url) {
                        return Err(ModScriptError::InvalidMenuSpec(format!(
                            "SetImage image_url `{image_url}` must not contain `..`"
                        )));
                    }
                }
                MenuPatch::SetAlpha { alpha, .. } => {
                    if !alpha.is_finite() || !(0.0..=100.0).contains(alpha) {
                        return Err(ModScriptError::InvalidMenuSpec(
                            "SetAlpha alpha must be in 0..=100".to_string(),
                        ));
                    }
                }
                MenuPatch::SetProgress { fraction, .. } => {
                    if !fraction.is_finite() {
                        return Err(ModScriptError::InvalidMenuSpec(
                            "SetProgress fraction must be finite".to_string(),
                        ));
                    }
                }
                MenuPatch::SetValue { value, .. } => {
                    if !value.is_finite() {
                        return Err(ModScriptError::InvalidMenuSpec(
                            "SetValue value must be finite".to_string(),
                        ));
                    }
                }
                _ => {}
            }
        }
        let _ = self.get_owned_mut(mod_id, id)?;
        self.push_command(UiHostCommand::PatchMenu {
            mod_id: mod_id.to_string(),
            menu_id: id.to_string(),
            patches,
        })
    }

    fn on_menu_event(
        &mut self,
        mod_id: &str,
        id: &str,
        callback: MenuEventCallback,
    ) -> Result<(), ModScriptError> {
        let entry = self.get_owned_mut(mod_id, id)?;
        entry.callbacks.push(callback);
        Ok(())
    }
}

/// Versioned WIT/JSON envelope shared with `crates/mod_lua` and `crates/mod_wasm`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WitUiEnvelope<T> {
    pub wit_version: String,
    pub mod_id: String,
    pub payload: T,
}

impl<T: Serialize> WitUiEnvelope<T> {
    pub fn new(mod_id: impl Into<String>, payload: T) -> Self {
        Self {
            wit_version: OPENHERO_MOD_UI_WIT_VERSION.to_string(),
            mod_id: mod_id.into(),
            payload,
        }
    }

    pub fn to_json(&self) -> Result<String, ModScriptError> {
        serde_json::to_string(self).map_err(|e| ModScriptError::SerializationError(e.to_string()))
    }
}

/// WIT command variants sent from WASM/Lua guests to the host UI bridge.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum WitUiCommand {
    RegisterMenu {
        spec: MenuSpec,
    },
    OpenMenu {
        menu_id: String,
    },
    CloseMenu {
        menu_id: String,
    },
    PatchMenu {
        menu_id: String,
        patches: Vec<MenuPatch>,
    },
    UnmountMenu {
        menu_id: String,
    },
}

/// Serializable WIT event payload delivered from host to WASM/Lua guests.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WitUiEvent {
    pub menu_id: String,
    pub widget_id: String,
    pub kind: String,
    pub payload: serde_json::Value,
}

impl From<&CustomMenuEvent> for WitUiEvent {
    fn from(event: &CustomMenuEvent) -> Self {
        Self {
            menu_id: event.menu_id.clone(),
            widget_id: event.widget_id.clone(),
            kind: event.kind.as_str().to_string(),
            payload: external_value_to_json(&event.payload),
        }
    }
}

/// Converts a Ruffle `external::Value` into a `serde_json::Value` for WIT/Lua transport.
pub fn external_value_to_json(value: &Value) -> serde_json::Value {
    match value {
        Value::Undefined | Value::Null => serde_json::Value::Null,
        Value::Bool(b) => serde_json::Value::Bool(*b),
        Value::Number(n) => serde_json::Number::from_f64(*n)
            .map_or(serde_json::Value::Null, serde_json::Value::Number),
        Value::String(s) => serde_json::Value::String(s.clone()),
        Value::Object(map) => {
            let obj = map
                .iter()
                .map(|(k, v)| (k.clone(), external_value_to_json(v)))
                .collect();
            serde_json::Value::Object(obj)
        }
        Value::List(items) => {
            serde_json::Value::Array(items.iter().map(external_value_to_json).collect())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::custom_menu::{LabelStyle, MenuAnchor, Rect, WidgetSpec, WindowChrome};

    fn sample_spec(id: &str) -> MenuSpec {
        MenuSpec {
            id: id.to_string(),
            title: "Sample".to_string(),
            chrome: WindowChrome::ModernSmallWindow,
            size: [320.0, 200.0],
            anchor: MenuAnchor::centered(0.0, 0.0),
            draggable: true,
            modal: false,
            close_on_escape: true,
            cache_static_chrome: true,
            children: vec![WidgetSpec::Label {
                id: "status".to_string(),
                rect: Rect::new(16.0, 40.0, 280.0, 24.0),
                text: "Idle".to_string(),
                style: LabelStyle::Body,
            }],
        }
    }

    #[test]
    fn register_open_patch_event_close_round_trip() {
        let mut bridge = ModUiBridge::new();
        bridge
            .register_menu("dps-mod", sample_spec("dps_meter"))
            .expect("register");
        bridge.open_menu("dps-mod", "dps_meter").expect("open");
        assert!(bridge.is_menu_open("dps_meter"));

        bridge
            .on_menu_event(
                "dps-mod",
                "dps_meter",
                Arc::new(|event, budget, host| {
                    budget.consume_instructions(250)?;
                    budget.alloc_bytes(1024)?;
                    if event.widget_id == "btn_reset" {
                        host.patch_menu(
                            "dps-mod",
                            &event.menu_id,
                            vec![MenuPatch::SetText {
                                widget_id: "status".to_string(),
                                text: "Reset".to_string(),
                            }],
                        )?;
                    }
                    budget.free_bytes(1024);
                    Ok(())
                }),
            )
            .expect("on_menu_event");

        let _initial = bridge.drain_commands();
        let notices = bridge.dispatch_event(&CustomMenuEvent {
            menu_id: "dps_meter".to_string(),
            widget_id: "btn_reset".to_string(),
            kind: CustomMenuEventKind::Click,
            payload: Value::Null,
        });
        assert!(notices.is_empty());

        let cmds = bridge.drain_commands();
        assert_eq!(cmds.len(), 1);
        assert!(matches!(
            &cmds[0],
            UiHostCommand::PatchMenu { menu_id, patches, .. }
                if menu_id == "dps_meter" && patches.len() == 1
        ));

        bridge.close_menu("dps-mod", "dps_meter").expect("close");
        assert!(!bridge.is_menu_open("dps_meter"));
    }

    #[test]
    fn enforces_instruction_and_memory_budgets() {
        let mut bridge = ModUiBridge::with_default_budget(ScriptBudget {
            max_instructions: 1_000,
            max_memory_bytes: 2_048,
        });
        bridge
            .register_menu("bad-mod", sample_spec("bad_menu"))
            .unwrap();

        bridge
            .on_menu_event(
                "bad-mod",
                "bad_menu",
                Arc::new(|_, budget, _| {
                    budget.consume_instructions(1_001)?;
                    Ok(())
                }),
            )
            .unwrap();

        let notices = bridge.dispatch_event(&CustomMenuEvent {
            menu_id: "bad_menu".to_string(),
            widget_id: "status".to_string(),
            kind: CustomMenuEventKind::Click,
            payload: Value::Null,
        });
        assert_eq!(notices.len(), 1);
        assert!(matches!(
            &notices[0],
            ModScriptNotice::BudgetExceeded { mod_id, menu_id, reason }
                if mod_id == "bad-mod" && menu_id == "bad_menu" && reason.contains("instruction")
        ));

        // Now test memory budget enforcement.
        let mut mem_bridge = ModUiBridge::with_default_budget(ScriptBudget {
            max_instructions: 10_000,
            max_memory_bytes: 512,
        });
        mem_bridge
            .register_menu("mem-mod", sample_spec("mem_menu"))
            .unwrap();
        mem_bridge
            .on_menu_event(
                "mem-mod",
                "mem_menu",
                Arc::new(|_, budget, _| {
                    budget.alloc_bytes(600)?;
                    Ok(())
                }),
            )
            .unwrap();

        let notices = mem_bridge.dispatch_event(&CustomMenuEvent {
            menu_id: "mem_menu".to_string(),
            widget_id: "status".to_string(),
            kind: CustomMenuEventKind::Click,
            payload: Value::Null,
        });
        assert!(matches!(
            notices.as_slice(),
            [ModScriptNotice::BudgetExceeded { reason, .. }] if reason.contains("memory")
        ));
    }

    #[test]
    fn enforces_mod_ownership_and_wit_json_round_trip() {
        let mut bridge = ModUiBridge::new();
        let reg_json = WitUiEnvelope::new(
            "wasm-mod",
            WitUiCommand::RegisterMenu {
                spec: sample_spec("wasm_panel"),
            },
        )
        .to_json()
        .expect("serialize WitUiCommand");

        bridge
            .execute_wit_command_json(&reg_json)
            .expect("execute WitUiCommand");
        assert!(bridge.menu_spec("wasm_panel").is_some());

        let err = bridge
            .open_menu("other-mod", "wasm_panel")
            .expect_err("different mod must not open");
        assert!(matches!(err, ModScriptError::PermissionDenied { .. }));

        let evt = CustomMenuEvent {
            menu_id: "wasm_panel".to_string(),
            widget_id: "chrome_close".to_string(),
            kind: CustomMenuEventKind::Close,
            payload: Value::Null,
        };
        let wit_evt = WitUiEvent::from(&evt);
        let evt_json = WitUiEnvelope::new("wasm-mod", wit_evt)
            .to_json()
            .expect("serialize WitUiEvent");
        assert!(evt_json.contains(OPENHERO_MOD_UI_WIT_VERSION));
        assert!(evt_json.contains("wasm_panel"));
    }

    #[test]
    fn caps_notices_and_checks_queue_before_register_menu_mutation() {
        let mut bridge = ModUiBridge::with_default_budget(ScriptBudget {
            max_instructions: 10,
            max_memory_bytes: 1024,
        });
        bridge
            .register_menu("mod_a", sample_spec("menu_a"))
            .expect("register menu_a");
        bridge
            .on_menu_event(
                "mod_a",
                "menu_a",
                Arc::new(|_ev, tracker, _host| {
                    tracker.consume_instructions(100)?;
                    Ok(())
                }),
            )
            .expect("attach callback");
        let _ = bridge.drain_commands();

        for i in 0..(MAX_NOTICES + 15) {
            bridge.dispatch_event(&CustomMenuEvent {
                menu_id: "menu_a".to_string(),
                widget_id: format!("w_{i}"),
                kind: CustomMenuEventKind::Click,
                payload: Value::Null,
            });
        }
        let notices = bridge.drain_notices();
        assert_eq!(notices.len(), MAX_NOTICES);

        // Fill pending_commands to MAX_PENDING_COMMANDS, then verify register_menu
        // fails with QueueFull without overwriting menu_a's existing callbacks/spec.
        for i in 0..MAX_PENDING_COMMANDS {
            bridge
                .patch_menu(
                    "mod_a",
                    "menu_a",
                    vec![MenuPatch::SetVisible {
                        widget_id: format!("w_{i}"),
                        visible: true,
                    }],
                )
                .expect("queue patch");
        }
        let mut updated_spec = sample_spec("menu_a");
        updated_spec.title = "OVERWRITTEN".to_string();
        let err = bridge
            .register_menu("mod_a", updated_spec)
            .expect_err("full queue must reject register_menu");
        assert!(matches!(err, ModScriptError::QueueFull));
        assert_eq!(bridge.menu_spec("menu_a").unwrap().title, "Sample");
        assert_eq!(bridge.menus.get("menu_a").unwrap().callbacks.len(), 1);

        // open_menu, close_menu, and unregister_menu must not mutate state on QueueFull.
        assert!(!bridge.is_menu_open("menu_a"));
        assert!(matches!(
            bridge.open_menu("mod_a", "menu_a"),
            Err(ModScriptError::QueueFull)
        ));
        assert!(!bridge.is_menu_open("menu_a"));
        assert!(matches!(
            bridge.unregister_menu("mod_a", "menu_a"),
            Err(ModScriptError::QueueFull)
        ));
        assert!(bridge.menu_spec("menu_a").is_some());

        // SetImage with `..` traversal must be rejected.
        let _ = bridge.drain_commands();
        let bad_patch = bridge.patch_menu(
            "mod_a",
            "menu_a",
            vec![MenuPatch::SetImage {
                widget_id: "status".to_string(),
                image_url: "img://../secret.dds".to_string(),
            }],
        );
        assert!(matches!(bad_patch, Err(ModScriptError::InvalidMenuSpec(_))));
    }
}
