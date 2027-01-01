//! Scaleform `ExternalInterface` bridge between ActionScript and `GameData`.

use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::rc::Rc;
use std::sync::Arc;

use ruffle_core::context::UpdateContext;
use ruffle_core::external::ExternalInterfaceProvider;

use crate::Value;
use crate::custom_menu::{CustomMenuEvent, MAX_CUSTOM_MENU_EVENTS};
use crate::ext;
use crate::game::{self, GameData};
use crate::options::{OpenHeroOptions, option_description_data, serialize_profile_xml};
use crate::presets::{self, InUse, Preset, Presets, Step, answer};
use crate::style_presets::{SHARED, StyleLayout, Target};

/// The question for the character's name.
const CHARACTER: &str = "getsPlayerName";

/// Maximum number of queued host commands retained on [`Bridge`].
pub(crate) const MAX_BRIDGE_COMMANDS: usize = 4096;

/// The game's side of the HUD's calls, shared with the external interface.
pub(crate) struct Bridge {
    pub(crate) game: Arc<GameData>,
    pub(crate) options: OpenHeroOptions,
    pub(crate) colours_value: Option<Value>,
    pub(crate) in_conversation: bool,
    /// Pending GUI profile options edited via SWTOR's Interface Editor:
    /// `(bucket, option) -> serialized value`.
    pub(crate) profile_edits: presets::Options,
    /// GUI option changes queued by `_root.setGUIOption` to echo back via
    /// `GUIProfileManager.handleGUIOptionChange` (SWTOR's `setGUIOption` relies
    /// on the C++ host echoing every change back into Flash).
    pub(crate) pending_gui_options: Vec<(String, String, Value)>,
    /// `GUIOptions` key/value pairs queued by `cmdSetOptionValue` (such as
    /// `GUI_MiniMapZoom`) to echo back via `onChangedGUIOptions`.
    pub(crate) pending_hud_options: Vec<Value>,
    /// The interface presets, and the one in use.
    pub(crate) presets: Presets,
    pub(crate) preset: InUse,
    /// The combat style whose preset the interface shows.
    pub(crate) style: StyleLayout,
    /// Whose preset is in use: [`SHARED`], or the style's own by its name.
    pub(crate) slot: String,
    /// The shared preset and the options of the interface, while the player
    /// edits the style's own default preset in its place.
    shared_before: Option<(InUse, presets::Options)>,
    /// The style's own preset was deleted while it was in use.
    own_is_gone: bool,
    /// What the movie has done with them since [`Bridge::preset_step`] looked.
    preset_was_saved: bool,
    preset_wanted: Option<String>,
    pub(crate) presets_changed: bool,
    /// The host closes the Interface Editor, as with Escape. Otherwise it was
    /// closed by its X.
    pub(crate) host_closes_editor: bool,
    closed_by_x: bool,
    /// The parts of the HUD that were switched off when the host closed the
    /// editor.
    off_before: Vec<String>,
    /// Active UI localization language set via `fscommand("setLanguage", ...)`.
    pub(crate) language: String,
    /// Active HUD viewport dimensions for `getsScreenWidth` / `getsScreenHeight`.
    pub(crate) viewport_width: f64,
    pub(crate) viewport_height: f64,
    /// Movie variables cached by `fscommand("setVarAndCache", ...)`.
    pub(crate) cached_vars: HashMap<String, Value>,
    /// Pending `(var_path, value)` writes queued by `fscommand("setVarAndCache", ...)`.
    pub(crate) pending_var_sets: Vec<(String, Value)>,
    /// General `fscommand(command, args)` calls forwarded to the host.
    pub(crate) fs_commands: Vec<(String, String)>,
    pub(crate) to_load: Option<u32>,
    pub(crate) loaded: u32,
    /// How often the HUD has made each call, by name, for checks.
    pub(crate) calls: HashMap<String, u32>,
    /// Commands for the host to act on, oldest first (see [`FORWARDED`]).
    pub(crate) commands: Vec<(String, Vec<Value>)>,
    /// Number of commands dropped due to [`MAX_BRIDGE_COMMANDS`] cap.
    pub(crate) commands_dropped: u64,
    /// Bounded queue of custom menu events from `cmdOpenHeroCustomEvent` (`BR-01`).
    pub(crate) custom_menu_events: VecDeque<CustomMenuEvent>,
    /// Number of custom menu events dropped due to [`MAX_CUSTOM_MENU_EVENTS`] cap.
    pub(crate) custom_menu_events_dropped: u64,
    /// Bridge-scoped front-end answer overrides (`FA-08`).
    pub(crate) answers: HashMap<String, Value>,
    pub(crate) answerer: Option<crate::front_end::Answerer>,
    /// The dragger asked the host for the icon it is to carry
    /// (`cmdDragIconBegin`); the HUD holds the mouse until it comes.
    pub(crate) drag_begun: bool,
    /// True while a Flash icon drag is active (`IN-03`).
    pub(crate) is_dragging: bool,
    /// The HUD listens for clicks in the game world
    /// (`MouseManager.registerForGameClicks` -> `cmdRegisterGameMouseInterest`).
    pub(crate) game_mouse_interest: bool,
    /// The dragger ended or cleared its drag (`cmdDragIconEnd`,
    /// `cmdDragIconClear`) since the host last reset this.
    pub(crate) drag_ended: bool,
}

/// The commands the HUD sends that the host acts on. The HUD makes some
/// more that the host ignores. `cmdPlaySound` carries a Wwise event name,
/// and the host plays it as an interface sound.
///
/// A bar slot sends `cmdUseAbility` (`abilityID`, `containerID`) when populated
/// as `ICONBUTTONID_TYPE_ABILITY`, or `cmdUseQckLink` (`slot`) when populated
/// as a quick-link. `cmdAbilityActivate` (`ability`, `caster`, `target`) comes
/// from other windows, such as the ability list.
pub const FORWARDED: &[&str] = &[
    "cmdUseQckLink",
    "cmdUseAbility",
    "cmdAbilityActivate",
    "cmdRemoveEffect",
    "cmdDragIconBegin",
    "cmdDragIconEnd",
    "cmdDragIconClear",
    "cmdUseItem",
    "cmdLootTakeAll",
    "cmdCloseLootWindow",
    "cmdGroupLootSelection",
    "cmdActivateEquipment",
    "cmdSocialHideHelmet",
    "cmdUnifyAppearanceToChest",
    "cmdSetPlayerDarkSideCorruptionVisibility",
    "cmdSendChat",
    "cmdAbandonQuest",
    "cmdResetQuest",
    "cmdTrackQuest",
    "cmdSelectDiscipline",
    "cmdCommitDiscipline",
    "cmdSetOptionValue",
    "cmdOptionPreChangeCallback",
    "OnCancelChangeOptionValues",
    "cmdOpenHeroMenubarSelect",
    "cmdOpenHeroPanelClosed",
    "cmdOpenHeroSaveMenu",
    "cmdConversationChoiceRequest",
    "cmdCommitConversationRequest",
    "cmdConversationSkip",
    "cmdToggleCharacterSheetWindow",
    "cmdToggleDisciplinesWindow",
    "cmdToggleAbilitiesWindow",
    "cmdToggleShipSheet",
    "cmdToggleCrewSkillsWindow",
    "cmdToggleGalaxyMapWindow",
    "cmdInventoryWindowOpened",
    "cmdInventoryWindowClosed",
    "cmdOnWorldMapOpened",
    "cmdOnWorldMapClosed",
    "cmdShowMapLink",
    "cmdToggleLayoutWindow",
    "cmdEditWindowClosed",
    "cmdWindowStatusCallback",
    "cmdSetCrewSkillsWindowEnabled",
    "cmdCloseMailBox",
    "cmdOpenMailMessage",
    "cmdClosedMailMessage",
    "cmdDeleteMailMessage",
    "cmdTakeAllAttachments",
    "cmdTakeMailCreditsAndItemsAttachments",
    "cmdPlaySound",
    "cmdSetMiniMapZoom",
];

impl Bridge {
    pub(crate) fn new(game: Arc<GameData>) -> Self {
        Self {
            presets: Presets::of(&game),
            preset: InUse {
                name: presets::DEFAULT.to_string(),
                options: presets::Options::new(),
            },
            style: StyleLayout::default(),
            slot: SHARED.to_string(),
            shared_before: None,
            own_is_gone: false,
            preset_was_saved: false,
            preset_wanted: None,
            presets_changed: false,
            host_closes_editor: false,
            closed_by_x: false,
            off_before: Vec::new(),
            game,
            options: OpenHeroOptions::default(),
            colours_value: None,
            in_conversation: false,
            profile_edits: presets::Options::new(),
            pending_gui_options: Vec::new(),
            pending_hud_options: Vec::new(),
            language: "en-us".to_string(),
            viewport_width: 1920.0,
            viewport_height: 1080.0,
            cached_vars: HashMap::new(),
            pending_var_sets: Vec::new(),
            fs_commands: Vec::new(),
            to_load: None,
            loaded: 0,
            calls: HashMap::new(),
            commands: Vec::new(),
            commands_dropped: 0,
            custom_menu_events: VecDeque::new(),
            custom_menu_events_dropped: 0,
            answers: HashMap::new(),
            answerer: None,
            drag_begun: false,
            is_dragging: false,
            game_mouse_interest: false,
            drag_ended: false,
        }
    }

    pub(crate) fn set_viewport_size(&mut self, width: u32, height: u32) {
        self.viewport_width = f64::from(width.max(1));
        self.viewport_height = f64::from(height.max(1));
    }

    pub(crate) fn is_dragging(&self) -> bool {
        self.is_dragging
    }

    #[allow(dead_code)]
    pub(crate) fn set_answer(&mut self, key: &str, value: Value) {
        if matches!(value, Value::Undefined) {
            self.answers.remove(key);
        } else {
            self.answers.insert(key.to_string(), value);
        }
    }

    #[allow(dead_code)]
    pub(crate) fn set_answers_batch(&mut self, entries: impl IntoIterator<Item = (String, Value)>) {
        for (key, value) in entries {
            if matches!(value, Value::Undefined) {
                self.answers.remove(&key);
            } else {
                self.answers.insert(key, value);
            }
        }
    }

    #[allow(dead_code)]
    pub(crate) fn set_answerer(
        &mut self,
        answerer: impl FnMut(&str, &[Value]) -> Option<Value> + Send + 'static,
    ) {
        self.answerer = Some(Box::new(answerer));
    }

    #[allow(dead_code)]
    pub(crate) fn clear_answerer(&mut self) {
        self.answerer = None;
    }

    #[allow(dead_code)]
    pub(crate) fn clear_front_end_overrides(&mut self) {
        self.answers.clear();
        self.answerer = None;
        crate::front_end::clear_front_end_overrides();
    }

    pub(crate) fn drain_custom_menu_events(&mut self) -> Vec<CustomMenuEvent> {
        self.custom_menu_events.drain(..).collect()
    }

    fn push_custom_menu_event(&mut self, args: &[Value]) {
        let Some(event) = CustomMenuEvent::from_external_args(args) else {
            return;
        };
        if self.custom_menu_events.len() >= MAX_CUSTOM_MENU_EVENTS {
            self.custom_menu_events.pop_front();
            self.custom_menu_events_dropped += 1;
            if self.custom_menu_events_dropped == 1
                || self.custom_menu_events_dropped.is_multiple_of(1024)
            {
                eprintln!(
                    "flash hud: custom menu event queue full ({MAX_CUSTOM_MENU_EVENTS}), dropped {} oldest event(s)",
                    self.custom_menu_events_dropped
                );
            }
        }
        self.custom_menu_events.push_back(event);
    }

    fn push_command(&mut self, name: &str, args: &[Value]) {
        if self.commands.len() >= MAX_BRIDGE_COMMANDS {
            self.commands_dropped += 1;
            if self.commands_dropped == 1 || self.commands_dropped.is_multiple_of(1024) {
                eprintln!(
                    "flash hud: bridge command queue full ({MAX_BRIDGE_COMMANDS}), dropped {} command(s) (latest: {name})",
                    self.commands_dropped
                );
            }
            return;
        }
        self.commands.push((name.to_string(), args.to_vec()));
    }

    pub(crate) fn answer(&mut self, name: &str, args: &[Value]) -> Value {
        static TRACK_CALLS: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        let track_calls = *TRACK_CALLS.get_or_init(|| {
            cfg!(debug_assertions) || std::env::var_os("OPENHERO_FLASH_CALLS").is_some()
        });
        let count = if track_calls {
            if let Some(c) = self.calls.get_mut(name) {
                *c += 1;
                *c
            } else {
                self.calls.insert(name.to_string(), 1);
                1
            }
        } else {
            0
        };
        if matches!(
            name,
            "cmdDragIconBegin" | "cmdDragIconBeginWithAdditionalID" | "cmdDragCrewSkillBegin"
        ) {
            self.drag_begun = true;
            self.is_dragging = true;
        }
        if matches!(
            name,
            "cmdDragIconEnd" | "cmdDragIconClear" | "handleDroppedOntoSelf"
        ) {
            self.drag_ended = true;
            self.is_dragging = false;
        }
        if name == "cmdRegisterGameMouseInterest" {
            self.game_mouse_interest = matches!(args.first(), Some(Value::Bool(true)))
                || matches!(args.first(), Some(Value::Number(n)) if *n != 0.0);
        }
        // `OPENHERO_FLASH_CALLS=<text>`: each HUD call whose name holds the
        // text, with its arguments and the answer, the first few times it
        // comes (an empty text logs every call).
        static FLASH_CALLS_FILTER: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
        let traced = track_calls
            && count <= 3
            && FLASH_CALLS_FILTER
                .get_or_init(|| {
                    std::env::var("OPENHERO_FLASH_CALLS")
                        .ok()
                        .map(|s| s.to_ascii_lowercase())
                })
                .as_deref()
                .is_some_and(|want| name.to_ascii_lowercase().contains(want));
        let answer = self.answer_call(name, args);
        if traced {
            eprintln!("flash call: {name} {args:?} -> {answer:?}");
        }
        answer
    }

    fn answer_call(&mut self, name: &str, args: &[Value]) -> Value {
        if name == "cmdOpenHeroCustomEvent" {
            self.push_custom_menu_event(args);
            return Value::Undefined;
        }
        if matches!(name, "cmdSetOptionValue" | "cmdOptionPreChangeCallback")
            && crate::options::route_option_command(name, args)
        {
            return Value::Undefined;
        }
        if name == "cmdSetOptionValue"
            && let (Some(Value::String(id)), Some(val)) = (args.first(), args.get(1))
            && id == "GUI_MiniMapZoom"
        {
            self.pending_hud_options.push(Value::String(id.clone()));
            self.pending_hud_options.push(val.clone());
        }
        if name == "cmdEditWindowClosed" {
            self.closed_by_x = !std::mem::take(&mut self.host_closes_editor);
        }
        if ext::should_forward_command(name) || crate::front_end::forwarded(name) {
            self.push_command(name, args);
        }
        if let Some(mut answerer) = self.answerer.take() {
            let res = answerer(name, args);
            if self.answerer.is_none() {
                self.answerer = Some(answerer);
            }
            if let Some(answer) = res {
                return answer;
            }
        }
        if let Some(answer) = crate::front_end::lookup_answer_map(&self.answers, name, args) {
            return answer;
        }
        if let Some(answer) = crate::front_end::host_answer(name, args) {
            return answer;
        }
        let number = |i: usize| ext::arg_f64(args, i);
        let arg_u32 = |i: usize| ext::arg_u32(args, i);
        match name {
            "getsGUIColorTable" => {
                if let Some(cached) = &self.colours_value {
                    return cached.clone();
                }
                let built = Value::List(
                    self.game
                        .colour_table_slice()
                        .iter()
                        .cloned()
                        .map(Value::String)
                        .collect(),
                );
                self.colours_value = Some(built.clone());
                built
            }
            "getsScreenWidth" => Value::Number(self.viewport_width),
            "getsScreenHeight" => Value::Number(self.viewport_height),
            "guiIsPreferencesWindowEnabled" => Value::Bool(true),
            "guiIsVendorEnabled" => Value::Bool(self.game.vendor_open()),
            "cmdActivateVirtualRoom" => {
                let id = match args.first() {
                    Some(Value::String(s)) if s.eq_ignore_ascii_case("rtt_csheet_pc") => 1.0,
                    Some(Value::String(s)) if s.eq_ignore_ascii_case("rtt_legacydressingroom") => {
                        2.0
                    }
                    Some(Value::String(s)) if s.eq_ignore_ascii_case("rtt_csheet_cc") => 3.0,
                    _ => 4.0,
                };
                Value::Number(id)
            }
            "cmdUseAbility" | "cmdUseQckLink" => Value::Bool(true),
            "cmdToggleCompanionQuickbar" => {
                let set_opt = match args.first() {
                    Some(Value::Bool(b)) => Some(*b),
                    Some(Value::Number(n)) => Some(*n != 0.0),
                    _ => None,
                };
                Value::Bool(self.game.toggle_companion_quickbar(set_opt))
            }
            "getsInConversation" => Value::Bool(self.in_conversation),
            "getsOptionDescriptionData" => {
                option_description_data(self.presets.choices(&self.preset.name), &self.options)
            }
            "cmdGuiNumberOfComponentsToLoad" => {
                self.to_load = arg_u32(0);
                Value::Undefined
            }
            "cmdGuiNumberOfComponentsLoaded" => {
                self.loaded += 1;
                Value::Undefined
            }
            // Cooldowns, in seconds, by the timer id a slot was given. The
            // HUD draws the sweep from time left over the whole length.
            "getsCooldownTimeRemaining" => Value::Number(
                arg_u32(0)
                    .and_then(|id| self.game.timer(id))
                    .map_or(0.0, |t| t.remaining()),
            ),
            "getsCooldownDuration" => Value::Number(
                arg_u32(0)
                    .and_then(|id| self.game.timer(id))
                    .map_or(0.0, |t| t.duration),
            ),
            "getsGCDTimeRemaining" => Value::Number(self.game.gcd().map_or(0.0, |t| t.remaining())),
            // `GetsGeneral.getsLocalizedString(table, index)`: a string of a
            // GUI table, such as the word character select's Delete dialog
            // wants typed (`str.gui.characterselect`, 2: "DELETE").
            "getsLocalizedString" => match (args.first(), arg_u32(1)) {
                (Some(Value::String(table)), Some(id)) => {
                    Value::String(self.game.string(table, id).unwrap_or_default())
                }
                _ => ext::dispatch_query(&self.game, name, args).unwrap_or(Value::Undefined),
            },
            "cmdLocalizedString" => match (args.first(), arg_u32(1)) {
                (Some(Value::String(table)), Some(id)) => self
                    .game
                    .string(table, id)
                    .map_or(Value::Undefined, Value::String),
                _ => ext::dispatch_query(&self.game, name, args).unwrap_or(Value::Undefined),
            },
            "cmdLocalizedFormatFloat" | "cmdLocalizedFormatFloatWithPlacement" => match number(0) {
                Some(n) if n.is_finite() => {
                    let places = number(1).unwrap_or(2.0).clamp(0.0, 6.0) as usize;
                    Value::String(format!("{n:.places$}"))
                }
                _ => ext::dispatch_query(&self.game, name, args).unwrap_or(Value::Undefined),
            },
            "cmdLocalizedFormatIntegerWithPlacement" => match number(0) {
                Some(n) if n.is_finite() => Value::String(group_thousands(n)),
                _ => match args.first() {
                    Some(Value::String(s)) => Value::String(s.clone()),
                    _ => Value::String(String::new()),
                },
            },
            "cmdLocalizedStringWithClock" => {
                let hours = number(0).unwrap_or(0.0).clamp(0.0, 23.0) as u32;
                let mins = number(1).unwrap_or(0.0).clamp(0.0, 59.0) as u32;
                let fmt = number(2).unwrap_or(1.0) as i32;
                if fmt == 1 {
                    let (h12, ampm) = match hours {
                        0 => (12, "AM"),
                        1..=11 => (hours, "AM"),
                        12 => (12, "PM"),
                        _ => (hours - 12, "PM"),
                    };
                    Value::String(format!("{h12}:{mins:02} {ampm}"))
                } else {
                    Value::String(format!("{hours:02}:{mins:02}"))
                }
            }
            "getsKeyCodeLocalizedName" => match arg_u32(0) {
                Some(0) | None => Value::String(String::new()),
                Some(code) => Value::String(key_code_name(code)),
            },
            // Mission Tracker & Mission Log (`as.GetsGeneral` / `MissionsDataProvider`).
            "getsQuestUpdatedCount" => Value::List(vec![
                Value::Number(self.game.missions().len() as f64),
                Value::Number(25.0),
            ]),
            "getsQuestTracked" => arg_u32(0)
                .and_then(|id| self.game.mission_arc(id))
                .map_or(Value::Bool(false), |m| Value::Bool(m.is_tracked)),
            "getsQuestJournalDetails" => arg_u32(0)
                .and_then(|id| self.game.mission_arc(id))
                .map_or(Value::Undefined, |m| m.journal_details_value()),
            "getsQuestCanAbandon" => Value::Bool(true),
            "getsQuestCanReset" => Value::Bool(false),
            "getsQuestRelativeDifficulty" => Value::Number(0.0),
            "getsQuestTimer" => Value::Number(0.0),
            // World Map (`HudWorldMap.getMapInfoText` / `getMapPageName`).
            "getsDebugCurrentMapInfo" => {
                let info = self.game.map_info();
                Value::List(vec![
                    Value::String(info.area_name),
                    Value::String(info.area_id),
                    Value::String(info.map_name),
                ])
            }
            // The page the World Map shows (`WorldMapLeftPanel.textFieldMapName`).
            "getsWorldMapPageNameWithInstance" => Value::String(self.game.map_info().map_name),
            "getsAreaDisplayName" => Value::String(self.game.map_info().area_name),
            // Portrait level tooltip and header class/loadout queries.
            // All other Character Sheet, Equipment, Vanity, Map Bounds, Currency,
            // Codex, Ability, Effect, and Item queries dispatch through `ext::dispatch_query`.
            "getsCharacterPortraitLevelTooltip" => {
                Value::String(self.game.char_sheet().level_tooltip)
            }
            "getsPlayerActiveLoadoutName" => Value::String("Loadout 1".to_string()),
            "getsOriginClassName" => Value::String(self.options.loadout.clone()),
            "getsHexColorFromInt" => match number(0) {
                Some(n) => Value::String(format!("{:06X}", (n as u32) & 0x00FF_FFFF)),
                None => Value::String("FFFFFF".into()),
            },
            "getsInstanceAvailability" => Value::Number(1.0),
            "getsCanReset" => Value::Bool(true),
            "getsMailCount" => Value::List(vec![
                Value::Number(0.0),
                Value::Number(0.0),
                Value::Number(0.0),
            ]),
            "getsOnlineFriendCount" => Value::Number(0.0),
            "getsGroupMemberCount" => Value::Number(0.0),
            "getsInstanceGroupMembers" => Value::List(Vec::new()),
            "getsIsEligibleForWelcomeWindow" => Value::Bool(false),
            "getsGuildMemberCounts" => Value::List(vec![Value::Number(0.0), Value::Number(0.0)]),
            "getsInspectCharacterLevel" => Value::Number(1.0),
            "getsInspectDamageStat" => Value::List(vec![
                Value::String("DAMAGE".into()),
                Value::String("0".into()),
            ]),
            "getsInspectSurvivabilityStat" => Value::List(vec![
                Value::String("SURVIVABILITY".into()),
                Value::String("0".into()),
            ]),
            "getsInspectSupportStat" => Value::List(vec![
                Value::String("SUPPORT".into()),
                Value::String("0".into()),
            ]),
            "getsInspectItemRankStat" => Value::List(vec![
                Value::String("ITEM RATING".into()),
                Value::String("0".into()),
            ]),
            "getsSpaceCombatVehicleHealth" | "getsSpaceCombatVehicleShieldEnergy" => {
                Value::List(vec![Value::Number(100.0), Value::Number(100.0)])
            }
            "openhero_enumerateProfiles" => {
                // GUIProfileManager.getProfileList expects:
                // [num_builtin, display0, file0, ..., num_player, pdisplay0, pfile0, ...]
                let shipped = self.presets.shipped();
                let players = self.presets.players();
                let mut out: Vec<Value> =
                    Vec::with_capacity(4 + shipped.len() * 2 + players.len() * 2);
                // The style's own default preset is offered only in that style.
                let default = self.style.has_default().then(|| &self.style.default_name);
                let count = shipped.len() + usize::from(default.is_some());
                out.push(Value::Number(count as f64));
                for (display, file) in shipped {
                    out.push(Value::String(display.clone()));
                    out.push(Value::String(file.clone()));
                }
                if let Some(name) = default {
                    out.push(Value::String(name.clone()));
                    out.push(Value::String(name.clone()));
                }
                out.push(Value::Number(players.len() as f64));
                for name in players {
                    out.push(Value::String(name.clone()));
                    out.push(Value::String(name));
                }
                Value::List(out)
            }
            "openhero_profileExist" => {
                let Some(Value::String(name)) = args.first() else {
                    return Value::Number(answer::CALL_ERROR);
                };
                if self.is_style_default(name) {
                    return Value::Number(answer::SHIPPED);
                }
                Value::Number(match self.presets.find(name) {
                    Some(Preset::Shipped(_)) => answer::SHIPPED,
                    Some(_) => answer::PLAYERS,
                    None => answer::NOT_FOUND,
                })
            }
            "openhero_setGUIOption" => {
                let (Some(Value::String(bucket)), Some(Value::String(opt)), Some(val)) =
                    (args.first(), args.get(1), args.get(2))
                else {
                    return Value::Number(answer::CALL_ERROR);
                };
                let s = match val {
                    Value::Bool(b) => b.to_string(),
                    // One that is no number would stay in the preset for good.
                    Value::Number(n) if n.is_finite() => format!("{n}"),
                    Value::String(t) => t.clone(),
                    _ => return Value::Number(answer::CALL_ERROR),
                };
                self.profile_edits.insert((bucket.clone(), opt.clone()), s);
                self.pending_gui_options
                    .push((bucket.clone(), opt.clone(), val.clone()));
                Value::Number(answer::OK)
            }
            "openhero_saveGUIProfile" => match args.first() {
                Some(Value::String(name)) => Value::Number(self.save_preset(name)),
                _ => Value::Number(answer::CALL_ERROR),
            },
            "openhero_loadGUIProfile" => match args.first() {
                Some(Value::String(name)) => Value::Number(self.want_preset(name)),
                _ => Value::Number(answer::CALL_ERROR),
            },
            "openhero_deleteGUIProfile" => match args.first() {
                Some(Value::String(name)) => Value::Number(self.delete_preset(name)),
                _ => Value::Number(answer::CALL_ERROR),
            },
            "openhero_decodeHyperlink" => match args.first() {
                Some(Value::String(encoded)) => Value::String(decode_hyperlink_payload(encoded)),
                _ => Value::String(String::new()),
            },
            "openhero_decodeHyperlinkAux" => match args.first() {
                Some(Value::String(encoded)) => Value::String(decode_hyperlink_aux(encoded)),
                _ => Value::String(String::new()),
            },
            "openhero_decodeHyperlinkFormat" => match args.first() {
                Some(Value::String(encoded)) => Value::String(decode_hyperlink_format(encoded)),
                _ => Value::String(String::new()),
            },
            _ => ext::dispatch_query(&self.game, name, args).unwrap_or(Value::Undefined),
        }
    }

    /// Saves the interface as it is now under this name, which is the preset in
    /// use from then on. Returns what the movie is told.
    fn save_preset(&mut self, name: &str) -> f64 {
        let name = presets::tidy(name);
        if self.is_style_default(&name) {
            return answer::FILE_ERROR;
        }
        let xml = serialize_profile_xml(&self.profile_edits, self.game.latest_profile_version());
        if let Err(error) = self.presets.save(&name, &xml) {
            eprintln!("SWTOR HUD interface preset: {name} was not saved: {error}");
            return answer::FILE_ERROR;
        }
        eprintln!("SWTOR HUD interface preset: {name} saved");
        self.use_preset(&name);
        self.preset_was_saved = true;
        answer::OK
    }

    /// Deletes one of the player's presets. Returns what the movie is told.
    fn delete_preset(&mut self, name: &str) -> f64 {
        // The movie then says that it cannot be changed.
        if self.is_style_default(name) {
            return answer::FILE_ERROR;
        }
        let in_use = self.slot != SHARED && self.is_in_use(name);
        let answer = self.presets.delete(name);
        self.own_is_gone |= in_use && answer == answer::OK;
        self.presets_changed = true;
        answer
    }

    /// Whether this is the name of the default preset that the combat style
    /// has of its own.
    pub(crate) fn is_style_default(&self, name: &str) -> bool {
        self.style.has_default()
            && presets::tidy(name).eq_ignore_ascii_case(&self.style.default_name)
    }

    fn is_in_use(&self, name: &str) -> bool {
        self.shared_before.is_none()
            && self.presets.find(name) == self.presets.find(&self.preset.name)
    }

    /// The movie wants this preset. It gets it once its script has ended
    /// ([`Self::preset_step`]). Returns what the movie is told now.
    fn want_preset(&mut self, name: &str) -> f64 {
        let name = presets::tidy(name);
        let answer = match self.presets.find(&name) {
            _ if self.is_style_default(&name) => answer::SHIPPED,
            Some(Preset::Shipped(_)) => answer::SHIPPED,
            Some(Preset::Own(file) | Preset::Client(file)) => {
                let has_options = |xml: String| !game::parse_profile(&xml).is_empty();
                if std::fs::read_to_string(file).is_ok_and(has_options) {
                    answer::PLAYERS
                } else {
                    answer::FILE_ERROR
                }
            }
            None if self.game.profile_raw(&name).is_some() => answer::SHIPPED,
            None => answer::FILE_ERROR,
        };
        if answer < answer::FILE_ERROR {
            self.preset_wanted = Some(name);
        }
        answer
    }

    /// The player chose this preset, and it holds the options there are now. It
    /// is written down for the combat style or as the shared one.
    pub(crate) fn use_preset(&mut self, name: &str) {
        let slot = self.presets.choose_by_hand(&self.style, name);
        self.show_preset(Target {
            slot,
            name: name.to_string(),
        });
    }

    /// This preset is in use from now on, and holds the options there are now.
    pub(crate) fn show_preset(&mut self, target: Target) {
        self.preset = InUse {
            name: target.name,
            options: self.profile_edits.clone(),
        };
        self.slot = target.slot;
        self.shared_before = None;
        self.presets_changed = true;
    }

    /// Whether the interface is the combat style's own default preset, because
    /// the player chose no other one for the style.
    pub(crate) fn shows_style_default(&self) -> bool {
        self.slot == SHARED && self.style.has_default()
    }

    /// The Interface Editor opens on the style's own default preset. That one
    /// is laid over the shared preset, and what the player changes now must
    /// not get into the shared one. So the two become one preset for as long as
    /// the editor is open. Returns its name.
    pub(crate) fn edit_style_default(&mut self) -> Option<String> {
        if !self.shows_style_default() || self.shared_before.is_some() {
            return None;
        }
        self.shared_before = Some((self.preset.clone(), self.profile_edits.clone()));
        for option in &self.style.layout {
            self.profile_edits.insert(
                (option.bucket.clone(), option.option.clone()),
                presets::text_of(&option.value),
            );
        }
        let name = self.style.default_name.clone();
        self.preset = InUse {
            name: name.clone(),
            options: self.profile_edits.clone(),
        };
        Some(name)
    }

    /// The editor is closed, and nothing was saved from the style's default
    /// preset. The shared preset is in use again as it was. Returns its name.
    pub(crate) fn end_style_default(&mut self) -> Option<String> {
        let (preset, options) = self.shared_before.take()?;
        self.preset = preset;
        self.profile_edits = options;
        Some(self.preset.name.clone())
    }

    /// Whether the movie did something with the presets that
    /// [`Self::preset_step`] has not looked at.
    pub(crate) fn step_is_due(&self) -> bool {
        self.preset_was_saved
            || self.preset_wanted.is_some()
            || self.closed_by_x
            || self.own_is_gone
    }

    /// What the movie has done with the presets since the last look.
    pub(crate) fn preset_step(&mut self) -> Option<Step> {
        let saved = std::mem::take(&mut self.preset_was_saved);
        let wanted = self.preset_wanted.take();
        // The X gives up what was not saved. The movie loads the preset that it
        // has noted for that, which was not always the one in use.
        if std::mem::take(&mut self.closed_by_x)
            && (wanted.is_some() || self.profile_edits != self.preset.options)
        {
            return Some(Step::Back);
        }
        // The movie asks for SWTOR's default preset after a deletion.
        if std::mem::take(&mut self.own_is_gone) {
            return Some(Step::OwnIsGone);
        }
        match wanted {
            Some(name) if self.is_style_default(&name) => Some(if self.shared_before.is_some() {
                Step::Back
            } else {
                Step::StyleDefault
            }),
            Some(name) if self.is_in_use(&name) => Some(Step::Back),
            Some(name) => Some(Step::Load(name)),
            None => saved.then_some(Step::Saved),
        }
    }

    /// The movie asked for a preset while it was told of one. Such a request
    /// would never end.
    pub(crate) fn forget_wanted_preset(&mut self) {
        self.preset_wanted = None;
    }

    pub(crate) fn was_closed_by_x(&self) -> bool {
        self.closed_by_x
    }

    pub(crate) fn is_off(&self, part: &str) -> bool {
        let key = (part.to_string(), "enabled".to_string());
        self.profile_edits.get(&key).is_some_and(|v| v == "false")
    }

    /// Notes which parts of the HUD are switched off, before the host closes
    /// the editor.
    pub(crate) fn note_switches(&mut self) {
        self.off_before = self
            .profile_edits
            .iter()
            .filter(|((_, option), value)| option == "enabled" && *value == "false")
            .map(|((part, _), _)| part.clone())
            .collect();
    }

    /// The movie can switch a part on by itself while it closes the editor. The
    /// player did not ask for that, so it is not kept. Returns those parts.
    pub(crate) fn give_back_switches(&mut self) -> Vec<String> {
        let mut changed = std::mem::take(&mut self.off_before);
        changed.retain(|part| !self.is_off(part));
        for part in &changed {
            self.profile_edits
                .insert((part.clone(), "enabled".to_string()), "false".to_string());
            self.pending_gui_options
                .retain(|(p, option, _)| p != part || option != "enabled");
        }
        changed
    }

    /// The editor was closed with Escape or Start, which keeps what was
    /// changed. One of SWTOR's presets cannot be changed, so the player gets a
    /// new one, as in SWTOR.
    pub(crate) fn keep_preset_changes(&mut self) {
        if self.profile_edits == self.preset.options {
            return;
        }
        let name = match self.presets.find(&self.preset.name) {
            Some(Preset::Own(_) | Preset::Client(_)) if self.shared_before.is_none() => {
                self.preset.name.clone()
            }
            _ => {
                let character = crate::front_end::lookup_answer_map(&self.answers, CHARACTER, &[])
                    .or_else(|| crate::front_end::host_answer(CHARACTER, &[]));
                self.presets.free_name(match &character {
                    Some(Value::String(name)) => Some(name),
                    _ => None,
                })
            }
        };
        self.save_preset(&name);
    }

    /// An option that the host has set. It is no change that the editor could
    /// give up.
    pub(crate) fn set_by_host(&mut self, bucket: &str, option: &str, value: String) {
        let key = (bucket.to_string(), option.to_string());
        self.preset.options.insert(key.clone(), value.clone());
        self.profile_edits.insert(key, value);
    }

    pub(crate) fn all_loaded(&self) -> bool {
        self.to_load.is_some_and(|n| self.loaded >= n)
    }
}

/// 1610 as "1,610", the way the game shows counts.
pub(crate) fn group_thousands(n: f64) -> String {
    let digits = format!("{}", n.trunc().abs() as u64);
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    if n < 0.0 { format!("-{out}") } else { out }
}

/// Decode standard Base64 (`A-Z`, `a-z`, `0-9`, `+`, `/`, `=` padding) into bytes.
fn decode_base64(input: &str) -> Option<Vec<u8>> {
    let cleaned: Vec<u8> = input.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    if cleaned.is_empty() || !cleaned.len().is_multiple_of(4) {
        return None;
    }
    let val = |b: u8| -> Option<u8> {
        match b {
            b'A'..=b'Z' => Some(b - b'A'),
            b'a'..=b'z' => Some(b - b'a' + 26),
            b'0'..=b'9' => Some(b - b'0' + 52),
            b'+' => Some(62),
            b'/' => Some(63),
            _ => None,
        }
    };
    let mut out = Vec::with_capacity((cleaned.len() / 4) * 3);
    for chunk in cleaned.as_chunks::<4>().0 {
        let a = val(chunk[0])?;
        let b = val(chunk[1])?;
        out.push((a << 2) | (b >> 4));
        if chunk[2] != b'=' {
            let c = val(chunk[2])?;
            out.push((b << 4) | (c >> 2));
            if chunk[3] != b'=' {
                let d = val(chunk[3])?;
                out.push((c << 6) | d);
            }
        }
    }
    Some(out)
}

/// Decode a Base64 or plain SWTOR hyperlink payload into readable text.
pub fn decode_hyperlink_payload(encoded: &str) -> String {
    let trimmed = encoded.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if let Some(bytes) = decode_base64(trimmed) {
        if let Ok(s) = std::str::from_utf8(&bytes)
            && s.chars().all(|c| !c.is_control() || c == '\t' || c == '\n')
        {
            return s.to_string();
        }
        if bytes.len() >= 2 && bytes.len() % 2 == 0 {
            let units: Vec<u16> = bytes
                .as_chunks::<2>()
                .0
                .iter()
                .map(|c| u16::from_le_bytes([c[0], c[1]]))
                .take_while(|&u| u != 0)
                .collect();
            if let Ok(s) = String::from_utf16(&units)
                && !s.is_empty()
                && s.chars().all(|c| !c.is_control() || c == '\t' || c == '\n')
            {
                return s;
            }
        }
    }
    trimmed.to_string()
}

/// Extract auxiliary metadata from a SWTOR hyperlink payload (after `|` or `;`).
pub fn decode_hyperlink_aux(encoded: &str) -> String {
    let decoded = decode_hyperlink_payload(encoded);
    if let Some((_, aux)) = decoded.split_once('|') {
        return aux.to_string();
    }
    if let Some((_, aux)) = decoded.split_once(';') {
        return aux.to_string();
    }
    String::new()
}

/// Decode formatted display text for a SWTOR hyperlink.
pub fn decode_hyperlink_format(encoded: &str) -> String {
    let decoded = decode_hyperlink_payload(encoded);
    if let Some((head, _)) = decoded.split_once('|') {
        return head.to_string();
    }
    decoded
}

/// Display label for a non-zero SWTOR key code (returns empty when unbound or
/// unrecognized so quickslots never render `"UNDEFINED"`).
pub(crate) fn key_code_name(code: u32) -> String {
    match code {
        0x08 => "BKSP".to_string(),
        0x09 => "TAB".to_string(),
        0x0D => "RET".to_string(),
        0x20 => "SPC".to_string(),
        0x30..=0x39 | 0x41..=0x5A => (code as u8 as char).to_string(),
        0x60..=0x69 => format!("N{}", code - 0x60),
        0x70..=0x7B => format!("F{}", code - 0x6F),
        0xBA => ";".to_string(),
        0xBB => "=".to_string(),
        0xBC => ",".to_string(),
        0xBD => "-".to_string(),
        0xBE => ".".to_string(),
        0xBF => "/".to_string(),
        0xC0 => "`".to_string(),
        0xDB => "[".to_string(),
        0xDC => "\\".to_string(),
        0xDD => "]".to_string(),
        0xDE => "'".to_string(),
        _ => String::new(),
    }
}

pub(crate) struct Game(pub(crate) Rc<RefCell<Bridge>>);

impl ExternalInterfaceProvider for Game {
    fn call_method(&self, _context: &mut UpdateContext<'_>, name: &str, args: &[Value]) -> Value {
        let Ok(mut bridge) = self.0.try_borrow_mut() else {
            eprintln!("flash hud: re-entrant ExternalInterface.call({name}) skipped");
            return Value::Undefined;
        };
        bridge.answer(name, args)
    }

    fn on_callback_available(&self, _name: &str) {}

    fn get_id(&self) -> Option<String> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gui_is_vendor_enabled_reflects_game_vendor_open_state() {
        let dir = std::env::temp_dir().join("openhero_bridge_vendor_test");
        let _ = std::fs::create_dir_all(dir.join("Assets"));
        let install = tor_vfs::Install::open(&dir).expect("empty test install");
        let game = GameData::new(install);
        let mut bridge = Bridge::new(game.clone());

        assert_eq!(bridge.answer("guiIsVendorEnabled", &[]), Value::Bool(false));
        game.set_vendor_open(true);
        assert_eq!(bridge.answer("guiIsVendorEnabled", &[]), Value::Bool(true));
        game.set_vendor_open(false);
        assert_eq!(bridge.answer("guiIsVendorEnabled", &[]), Value::Bool(false));
    }
}

#[cfg(test)]
mod preset_tests {
    use super::*;

    /// A bridge whose presets are in an empty folder of their own.
    fn bridge(name: &str) -> (Bridge, std::path::PathBuf) {
        let folder = std::env::temp_dir().join(format!("openhero_preset_calls_{name}"));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(folder.join("Assets")).expect("a folder for the test");
        let install = tor_vfs::Install::open(&folder).expect("empty test install");
        let mut bridge = Bridge::new(GameData::new(install));
        bridge.presets = Presets::in_folder(&folder);
        bridge.set_answer(CHARACTER, Value::String("Satele".into()));
        (bridge, folder)
    }

    fn text(s: &str) -> Value {
        Value::String(s.into())
    }

    /// What `_root.<function>(name)` returns to the movie.
    fn call(bridge: &mut Bridge, function: &str, name: &str) -> f64 {
        match bridge.answer(&format!("openhero_{function}"), &[text(name)]) {
            Value::Number(n) => n,
            other => panic!("{function} answers a number and not {other:?}"),
        }
    }

    fn change(bridge: &mut Bridge, x: f64) {
        let args = [text("QuickBar1"), text("anchorXOffset"), Value::Number(x)];
        assert_eq!(
            bridge.answer("openhero_setGUIOption", &args),
            Value::Number(0.0)
        );
    }

    fn x_of(options: &presets::Options) -> Option<&str> {
        let key = ("QuickBar1".to_string(), "anchorXOffset".to_string());
        options.get(&key).map(String::as_str)
    }

    /// The movie's `saveProfile`: it refuses one of SWTOR's (1), asks before it
    /// saves over one of the player's (2), and saves any other.
    #[test]
    fn the_editor_can_save_over_the_players_own_preset() {
        let (mut bridge, _) = bridge("over");
        assert_eq!(call(&mut bridge, "profileExist", "Mine"), 6.0);
        change(&mut bridge, 10.0);
        assert_eq!(call(&mut bridge, "saveGUIProfile", "Mine"), 0.0);
        assert_eq!(call(&mut bridge, "profileExist", "Mine"), 2.0);
        assert_eq!(call(&mut bridge, "profileExist", "default"), 1.0);
        assert_eq!(call(&mut bridge, "saveGUIProfile", "Default"), 3.0);
        assert_eq!(bridge.preset.name, "Mine");

        change(&mut bridge, 25.0);
        assert_eq!(call(&mut bridge, "saveGUIProfile", "Mine"), 0.0);
        let Some(Preset::Own(file)) = bridge.presets.find("Mine") else {
            panic!("it is the player's own");
        };
        let saved = game::parse_profile(&std::fs::read_to_string(file).unwrap());
        assert_eq!(saved.len(), 1);
        assert_eq!(saved[0].value, game::OptionValue::Number(25.0));
        assert_eq!(bridge.presets.to_start_with(), "Mine");

        for (function, answer) in [
            ("profileExist", 4.0),
            ("saveGUIProfile", 4.0),
            ("loadGUIProfile", 4.0),
            ("deleteGUIProfile", 4.0),
        ] {
            let got = bridge.answer(&format!("openhero_{function}"), &[Value::Undefined]);
            assert_eq!(got, Value::Number(answer), "{function}");
        }
    }

    #[test]
    fn the_answers_to_loading_and_deleting_are_swtors_numbers() {
        let (mut bridge, folder) = bridge("numbers");
        assert_eq!(call(&mut bridge, "loadGUIProfile", "retro"), 1.0);
        assert_eq!(bridge.preset_step(), Some(Step::Load("retro".into())));
        assert_eq!(call(&mut bridge, "loadGUIProfile", "nobody"), 3.0);
        assert_eq!(bridge.preset_step(), None);

        change(&mut bridge, 1.0);
        call(&mut bridge, "saveGUIProfile", "Mine");
        assert_eq!(bridge.preset_step(), Some(Step::Saved));
        bridge.use_preset("retro");
        assert_eq!(call(&mut bridge, "loadGUIProfile", "Mine"), 2.0);
        assert_eq!(bridge.preset_step(), Some(Step::Load("Mine".into())));
        std::fs::write(folder.join("own").join("Broken.xml"), "no preset").unwrap();
        assert_eq!(call(&mut bridge, "loadGUIProfile", "Broken"), 3.0);
        assert_eq!(bridge.preset_step(), None);

        assert_eq!(call(&mut bridge, "deleteGUIProfile", "Mine"), 0.0);
        assert_eq!(call(&mut bridge, "deleteGUIProfile", "Mine"), 6.0);
        assert_eq!(call(&mut bridge, "deleteGUIProfile", "default"), 3.0);
    }

    /// With its X, the editor loads the preset that the movie has noted as the
    /// current one, which can be an older one.
    #[test]
    fn the_x_goes_back_to_what_was_saved_or_loaded_last() {
        let (mut bridge, _) = bridge("x");
        change(&mut bridge, 1.0);
        call(&mut bridge, "saveGUIProfile", "Old");
        change(&mut bridge, 10.0);
        call(&mut bridge, "saveGUIProfile", "New");
        bridge.preset_step();
        let close = |bridge: &mut Bridge| {
            bridge.answer("cmdEditWindowClosed", &[]);
            bridge.preset_step()
        };
        // The movie asks for the older one.
        call(&mut bridge, "loadGUIProfile", "Old");
        assert_eq!(close(&mut bridge), Some(Step::Back));
        assert_eq!(bridge.preset.name, "New");
        assert_eq!(x_of(&bridge.preset.options), Some("10"));
        // It puts the options back itself.
        change(&mut bridge, 0.0);
        assert_eq!(close(&mut bridge), Some(Step::Back));
        assert_eq!(x_of(&bridge.preset.options), Some("10"));
        // Nothing to give up, and the X does nothing.
        change(&mut bridge, 10.0);
        assert_eq!(close(&mut bridge), None);
        // Asking for the one in use gives up the changes too.
        change(&mut bridge, 7.0);
        call(&mut bridge, "loadGUIProfile", "new");
        assert_eq!(bridge.preset_step(), Some(Step::Back));
    }

    #[test]
    fn escape_and_start_keep_what_was_changed() {
        let (mut bridge, _) = bridge("escape");
        bridge.use_preset(presets::DEFAULT);
        let close = |bridge: &mut Bridge| {
            bridge.host_closes_editor = true;
            bridge.answer("cmdEditWindowClosed", &[]);
            bridge.keep_preset_changes();
            bridge.preset_step()
        };
        assert_eq!(close(&mut bridge), None, "nothing was changed");
        assert!(bridge.presets.players().is_empty());
        // SWTOR's own preset stays as it is, and the player gets one.
        change(&mut bridge, 10.0);
        assert_eq!(close(&mut bridge), Some(Step::Saved));
        assert_eq!(bridge.preset.name, "Satele 1");
        assert_eq!(bridge.presets.to_start_with(), "Satele 1");
        // From then on that one is saved.
        change(&mut bridge, 20.0);
        assert_eq!(close(&mut bridge), Some(Step::Saved));
        assert_eq!(bridge.presets.players(), ["Satele 1"]);
        assert_eq!(x_of(&bridge.preset.options), Some("20"));
        // The X is no longer taken for the host's.
        change(&mut bridge, 30.0);
        bridge.answer("cmdEditWindowClosed", &[]);
        assert_eq!(bridge.preset_step(), Some(Step::Back));
    }

    /// The overlay map came back each time the editor closed.
    #[test]
    fn a_part_that_the_movie_switches_on_while_it_closes_the_editor_stays_off() {
        let (mut bridge, _) = bridge("switches");
        let switch = |bridge: &mut Bridge, part: &str, on: bool| {
            let args = [text(part), text("enabled"), Value::Bool(on)];
            assert_eq!(
                bridge.answer("openhero_setGUIOption", &args),
                Value::Number(0.0)
            );
        };
        for part in ["HudWorldMap", "QuickBar3"] {
            switch(&mut bridge, part, false);
        }
        call(&mut bridge, "saveGUIProfile", "Mine");
        bridge.preset_step();
        // The player switches a quickbar on in the editor, and the movie the
        // map while it closes.
        switch(&mut bridge, "QuickBar3", true);
        bridge.host_closes_editor = true;
        bridge.note_switches();
        switch(&mut bridge, "HudWorldMap", true);
        bridge.answer("cmdEditWindowClosed", &[]);
        assert!(!bridge.was_closed_by_x());
        assert_eq!(bridge.give_back_switches(), ["HudWorldMap"]);
        assert!(bridge.is_off("HudWorldMap"));
        assert!(!bridge.is_off("QuickBar3"));
        let waits = |part: &str| bridge.pending_gui_options.iter().any(|(p, ..)| p == part);
        assert!(waits("QuickBar3") && !waits("HudWorldMap"));
        bridge.keep_preset_changes();
        assert!(
            bridge
                .preset
                .options
                .iter()
                .any(|((part, _), v)| { part == "HudWorldMap" && v == "false" })
        );
    }

    #[test]
    fn the_hud_scale_is_saved_with_a_preset_and_is_nothing_to_give_up() {
        let (mut bridge, _) = bridge("scale");
        change(&mut bridge, 1.0);
        call(&mut bridge, "saveGUIProfile", "Mine");
        bridge.preset_step();
        bridge.set_by_host("Global", "GlobalScale", "1.2".into());
        bridge.answer("cmdEditWindowClosed", &[]);
        assert_eq!(bridge.preset_step(), None);
        call(&mut bridge, "saveGUIProfile", "Mine");
        let Some(Preset::Own(file)) = bridge.presets.find("Mine") else {
            panic!("it is the player's own");
        };
        let xml = std::fs::read_to_string(file).unwrap();
        assert!(xml.contains(presets::HAS_SCALE));
        assert!(
            xml.contains("<GlobalScale Type=\"3\" Value=\"1.2\" />"),
            "{xml}"
        );
    }

    /// A style, with a default preset that moves the first quickbar or without.
    fn style(key: &str, default: bool) -> StyleLayout {
        let option = game::ProfileOption {
            bucket: "QuickBar1".into(),
            option: "anchorXOffset".into(),
            value: game::OptionValue::Number(-50.0),
        };
        StyleLayout {
            key: key.into(),
            default_name: if default { "Tactical Default" } else { "" }.into(),
            layout: if default { vec![option] } else { Vec::new() },
        }
    }

    #[test]
    fn edits_of_a_styles_default_preset_become_the_styles_own() {
        let (mut bridge, _) = bridge("style_default");
        change(&mut bridge, 10.0);
        call(&mut bridge, "saveGUIProfile", "Shared");
        bridge.preset_step();
        change(&mut bridge, 11.0);
        bridge.style = style("tactical", true);
        assert!(bridge.shows_style_default());

        // Opened and closed again: the shared preset is as it was, with what
        // was changed in it and not saved.
        assert_eq!(
            bridge.edit_style_default().as_deref(),
            Some("Tactical Default")
        );
        assert_eq!(bridge.edit_style_default(), None, "only once");
        assert_eq!(x_of(&bridge.profile_edits), Some("-50"));
        bridge.keep_preset_changes();
        assert_eq!(bridge.end_style_default().as_deref(), Some("Shared"));
        assert_eq!(x_of(&bridge.profile_edits), Some("11"));
        assert_eq!(x_of(&bridge.preset.options), Some("10"));
        assert_eq!(bridge.presets.players(), ["Shared"]);

        // The player cannot save over it or delete it.
        bridge.edit_style_default();
        assert_eq!(call(&mut bridge, "profileExist", "Tactical Default"), 1.0);
        assert_eq!(call(&mut bridge, "saveGUIProfile", "tactical default"), 3.0);
        assert_eq!(
            call(&mut bridge, "deleteGUIProfile", "Tactical Default"),
            3.0
        );
        assert_eq!(call(&mut bridge, "loadGUIProfile", "Tactical Default"), 1.0);
        assert_eq!(bridge.preset_step(), Some(Step::Back));

        // What is changed gets a name, and only this style uses it.
        change(&mut bridge, -70.0);
        bridge.keep_preset_changes();
        assert_eq!(bridge.preset_step(), Some(Step::Saved));
        assert_eq!(bridge.end_style_default(), None);
        assert_eq!(bridge.preset.name, "Satele 1");
        assert_eq!(bridge.slot, "tactical");
        assert!(!bridge.shows_style_default());
        assert_eq!(bridge.presets.of_style("tactical").name, "Satele 1");
        assert_eq!(bridge.presets.of_style("classic").name, "Shared");
        let Some(Preset::Own(file)) = bridge.presets.find("Shared") else {
            panic!("it is the player's own");
        };
        let saved = game::parse_profile(&std::fs::read_to_string(file).unwrap());
        assert_eq!(saved[0].value, game::OptionValue::Number(10.0));

        // The editor still offers the default one.
        call(&mut bridge, "loadGUIProfile", "Tactical Default");
        assert_eq!(bridge.preset_step(), Some(Step::StyleDefault));
    }

    #[test]
    fn a_styles_default_preset_is_offered_only_in_that_style() {
        let (mut bridge, _) = bridge("style_offer");
        let offers = |bridge: &mut Bridge| {
            let Value::List(list) = bridge.answer("openhero_enumerateProfiles", &[]) else {
                panic!("a list");
            };
            let shipped = bridge.presets.shipped().len() as f64;
            let named = list.contains(&text("Tactical Default"));
            assert_eq!(
                list[0],
                Value::Number(shipped + if named { 1.0 } else { 0.0 })
            );
            named
        };
        bridge.style = style("tactical", true);
        assert!(offers(&mut bridge));
        bridge.style = style("classic", false);
        assert!(!offers(&mut bridge));
        assert_eq!(call(&mut bridge, "profileExist", "Tactical Default"), 6.0);
        assert_eq!(call(&mut bridge, "loadGUIProfile", "Tactical Default"), 3.0);
    }

    #[test]
    fn deleting_a_styles_own_preset_keeps_the_choice_and_shows_the_shared_one() {
        let (mut bridge, _) = bridge("style_delete");
        change(&mut bridge, 1.0);
        call(&mut bridge, "saveGUIProfile", "Shared");
        bridge.presets.styles.choose("action", Some("Shared"));
        bridge.style = style("action", false);
        call(&mut bridge, "saveGUIProfile", "Mine");
        bridge.preset_step();
        assert_eq!(bridge.slot, "action");
        call(&mut bridge, "deleteGUIProfile", "Mine");
        // The movie then asks for SWTOR's.
        call(&mut bridge, "loadGUIProfile", "default");
        assert_eq!(bridge.preset_step(), Some(Step::OwnIsGone));
        assert_eq!(bridge.preset_step(), None);
        assert_eq!(bridge.presets.styles.preset("action"), Some("Mine"));
        assert_eq!(bridge.presets.of_style("action").name, "Shared");
    }

    #[test]
    fn a_number_that_is_none_does_not_get_into_a_preset() {
        let (mut bridge, _) = bridge("numbers_only");
        let args = [text("QuickBar1"), text("scale"), Value::Number(f64::NAN)];
        assert_eq!(
            bridge.answer("openhero_setGUIOption", &args),
            Value::Number(4.0)
        );
        assert!(bridge.profile_edits.is_empty());
        assert!(bridge.pending_gui_options.is_empty());
    }

    #[test]
    fn a_preset_comes_back_as_it_was_saved() {
        let options: presets::Options = [
            ("QuickBar1", "enabled", "true"),
            ("QuickBar1", "anchorXOffset", "-245.5"),
            ("ChatPanel_1", "tabName", "Group & \"Ops\" <1>"),
            ("Global", "LayoutEditorGridX", "16"),
        ]
        .into_iter()
        .map(|(b, o, v)| ((b.to_string(), o.to_string()), v.to_string()))
        .collect();
        let read = game::parse_profile(&serialize_profile_xml(&options, 5));
        assert_eq!(read, presets::typed(&options));
    }
}
