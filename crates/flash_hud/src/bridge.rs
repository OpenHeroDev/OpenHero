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
use crate::options::{
    OpenHeroOptions, find_user_profile_path, option_description_data, serialize_profile_xml,
    user_profiles_dir,
};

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
    pub(crate) profile_edits: std::collections::BTreeMap<(String, String), String>,
    /// GUI option changes queued by `_root.setGUIOption` to echo back via
    /// `GUIProfileManager.handleGUIOptionChange` (SWTOR's `setGUIOption` relies
    /// on the C++ host echoing every change back into Flash).
    pub(crate) pending_gui_options: Vec<(String, String, Value)>,
    /// `GUIOptions` key/value pairs queued by `cmdSetOptionValue` (such as
    /// `GUI_MiniMapZoom`) to echo back via `onChangedGUIOptions`.
    pub(crate) pending_hud_options: Vec<Value>,
    /// Profile name saved via `_root.saveGUIProfile` to notify Flash.
    pub(crate) pending_profile_saved: Option<String>,
    /// Profile name requested by `_root.loadGUIProfile(name)` to replay.
    pub(crate) pending_profile_load: Option<String>,
    /// Active UI localization language set via `fscommand("setLanguage", ...)`.
    pub(crate) language: String,
    /// Global screen-space scale factor set via `_root.setNameplatesScreenScale`.
    pub(crate) nameplates_screen_scale: f64,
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
            game,
            options: OpenHeroOptions::default(),
            colours_value: None,
            in_conversation: false,
            profile_edits: std::collections::BTreeMap::new(),
            pending_gui_options: Vec::new(),
            pending_hud_options: Vec::new(),
            pending_profile_saved: None,
            pending_profile_load: None,
            language: "en-us".to_string(),
            nameplates_screen_scale: 1.0,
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
    pub(crate) fn set_answers_batch(
        &mut self,
        entries: impl IntoIterator<Item = (String, Value)>,
    ) {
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
        let track_calls = *TRACK_CALLS
            .get_or_init(|| cfg!(debug_assertions) || std::env::var_os("OPENHERO_FLASH_CALLS").is_some());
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
        static FLASH_CALLS_FILTER: std::sync::OnceLock<Option<String>> =
            std::sync::OnceLock::new();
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
            "getsOptionDescriptionData" => option_description_data(&self.game, &self.options),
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
                let builtin = self.game.default_profiles();
                let mut player: Vec<String> = Vec::new();
                let mut add_dir = |dir: std::path::PathBuf| {
                    if let Ok(entries) = std::fs::read_dir(dir) {
                        for e in entries.flatten() {
                            let p = e.path();
                            if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("xml"))
                                && let Some(stem) = p.file_stem().and_then(|s| s.to_str())
                                && !builtin.iter().any(|(_, f)| f.eq_ignore_ascii_case(stem))
                                && !player.iter().any(|n| n.eq_ignore_ascii_case(stem))
                            {
                                player.push(stem.to_string());
                            }
                        }
                    }
                };
                add_dir(user_profiles_dir());
                if let Some(root) = self.game.install_root()
                    && let Some(settings) = game::find_swtor_settings_dir(&root)
                {
                    add_dir(settings.join("GUIProfiles"));
                }
                player.sort_by_key(|s| s.to_ascii_lowercase());
                let mut out: Vec<Value> =
                    Vec::with_capacity(2 + builtin.len() * 2 + player.len() * 2);
                out.push(Value::Number(builtin.len() as f64));
                for (display, file) in builtin {
                    out.push(Value::String(display));
                    out.push(Value::String(file));
                }
                out.push(Value::Number(player.len() as f64));
                for stem in player {
                    out.push(Value::String(stem.clone()));
                    out.push(Value::String(stem));
                }
                Value::List(out)
            }
            "openhero_profileExist" => {
                let exists = match args.first() {
                    Some(Value::String(name)) => {
                        self.game.default_profiles().iter().any(|(d, f)| {
                            f.eq_ignore_ascii_case(name) || d.eq_ignore_ascii_case(name)
                        }) || find_user_profile_path(&self.game, name).is_some()
                    }
                    _ => false,
                };
                Value::Bool(exists)
            }
            "openhero_setGUIOption" => {
                if let (Some(Value::String(bucket)), Some(Value::String(opt)), Some(val)) =
                    (args.first(), args.get(1), args.get(2))
                {
                    let s = match val {
                        Value::Bool(b) => {
                            if *b {
                                "true".into()
                            } else {
                                "false".into()
                            }
                        }
                        Value::Number(n) => format!("{n}"),
                        Value::String(t) => t.clone(),
                        _ => String::new(),
                    };
                    self.profile_edits.insert((bucket.clone(), opt.clone()), s);
                    self.pending_gui_options
                        .push((bucket.clone(), opt.clone(), val.clone()));
                }
                Value::Number(0.0)
            }
            "openhero_saveGUIProfile" => {
                let Some(Value::String(name)) = args.first() else {
                    return Value::Number(3.0);
                };
                let dir = user_profiles_dir();
                let _ = std::fs::create_dir_all(&dir);
                let xml =
                    serialize_profile_xml(&self.profile_edits, self.game.latest_profile_version());
                match std::fs::write(dir.join(format!("{name}.xml")), xml) {
                    Ok(()) => {
                        self.pending_profile_saved = Some(name.clone());
                        Value::Number(0.0) // GUI_PROFILE_OK
                    }
                    Err(_) => Value::Number(3.0), // GUI_PROFILE_FILE_ERROR
                }
            }
            "openhero_loadGUIProfile" => {
                let Some(Value::String(name)) = args.first() else {
                    return Value::Number(3.0);
                };
                let exists = self
                    .game
                    .default_profiles()
                    .iter()
                    .any(|(d, f)| f.eq_ignore_ascii_case(name) || d.eq_ignore_ascii_case(name))
                    || self.game.profile_raw(name).is_some()
                    || find_user_profile_path(&self.game, name).is_some();
                if !exists {
                    return Value::Number(3.0);
                }
                self.pending_profile_load = Some(name.clone());
                Value::Number(0.0)
            }
            "openhero_deleteGUIProfile" => {
                let Some(Value::String(name)) = args.first() else {
                    return Value::Number(3.0);
                };
                let path = user_profiles_dir().join(format!("{name}.xml"));
                if !path.exists() {
                    return Value::Number(3.0);
                }
                match std::fs::remove_file(path) {
                    Ok(()) => Value::Number(0.0),
                    Err(_) => Value::Number(3.0),
                }
            }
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
            "openhero_setNameplatesScreenScale" => {
                if let Some(Value::Number(scale)) = args.first()
                    && scale.is_finite()
                    && *scale > 0.0
                {
                    self.nameplates_screen_scale = *scale;
                }
                Value::Undefined
            }
            _ => ext::dispatch_query(&self.game, name, args).unwrap_or(Value::Undefined),
        }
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
