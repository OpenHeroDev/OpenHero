//! SWTOR's elevator panels. Using a panel opens the HUD's elevator window
//! (`UI.Window.ElevatorBoardWindow.ElevatorBoard`, drawn by
//! `bwaui_elevator_window`) with one button per floor. Picking a floor
//! (`cmdElevatorGoToFloor`) runs the panel script's event for that floor
//! ("On Custom:Floor_2"). That event fades the screen to black, moves the
//! player to the floor's marker with "Teleport To", and fades back in. A
//! shuttle's floor event uses "Travel To" instead and loads another area.
//!
//! The floors come from the panel's elevator package
//! ([`swtor_world::elevators`]). Floor names and window titles come from
//! the install's string tables via [`swtor_world::elevators::ElevatorStrings`],
//! falling back to map page display names, map notes, destination area names,
//! or the record name when an entry is missing or empty.
//! `docs/ELEVATOR-PANELS-SPEC.md` describes the data, the HUD window, and
//! every fallback made here.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, OnceLock};

use bevy::prelude::*;
use swtor_story::hydra::{self, Action, Script};
use swtor_world::elevators::{self, Marker, Package};

use crate::Game;
use crate::hydra_runner::{self, EvalContext};

/// How far a floor's panel may stand from the panel used for that floor
/// to be the one the player is on, in metres.
const SAME_PANEL_M: f32 = 10.0;

/// One floor's label and where its panel stands in this area.
#[derive(Debug, Clone, PartialEq)]
struct FloorLabel {
    name: String,
    /// Where the floor's panel stands, in metres. `None` when the panel is
    /// in another area (a shuttle stop) or the area does not place it.
    panel_at: Option<[f32; 3]>,
}

/// One elevator panel in the loaded area.
#[derive(Debug, Clone)]
pub struct Panel {
    /// The interactable's id.
    pub id: u64,
    pub record: String,
    /// Where it stands, in metres.
    pub at: [f32; 3],
    script: Arc<Script>,
    title: String,
    floors: Vec<FloorLabel>,
}

/// The loaded area's elevator panels.
static PANELS: Mutex<Vec<Panel>> = Mutex::new(Vec::new());
/// The panel the player used, by interactable id.
static USED: Mutex<Option<u64>> = Mutex::new(None);
/// The floor the player clicked in the window (from 1).
static PICKED: Mutex<Option<u32>> = Mutex::new(None);
/// The window was closed.
static CLOSED: Mutex<bool> = Mutex::new(false);

/// The floors "Disable Wnkavator" turned off while a script ran, by the
/// panel's script or record name in lower case. It lasts until the area
/// changes.
static TURNED_OFF: Mutex<Vec<(String, usize)>> = Mutex::new(Vec::new());

/// A script turned floor `floor` (from 1) off on the panel that `owner`, a
/// script or a placeable record, belongs to.
pub fn turn_off_floor(owner: &str, floor: usize) {
    let key = (owner.trim().to_ascii_lowercase(), floor);
    if let Ok(mut off) = TURNED_OFF.lock()
        && !off.contains(&key)
    {
        off.push(key);
    }
}

/// The floors a script turned off on this panel. A floor that the panel's
/// "On Use" event can turn off is left out, because [`disabled_floors`]
/// judges that event again each time the window opens.
fn turned_off(script: &Script, record: &str) -> HashSet<usize> {
    let judged_on_use: HashSet<usize> = script
        .event_named("On Use")
        .into_iter()
        .flat_map(|e| e.groups.iter())
        .flat_map(floors_disabled_by)
        .collect();
    TURNED_OFF
        .lock()
        .map(|off| {
            off.iter()
                .filter(|(owner, _)| {
                    owner.eq_ignore_ascii_case(&script.name) || owner.eq_ignore_ascii_case(record)
                })
                .map(|(_, floor)| *floor)
                .filter(|floor| !judged_on_use.contains(floor))
                .collect()
        })
        .unwrap_or_default()
}

/// The floors a group's "Disable Wnkavator" actions name.
fn floors_disabled_by(group: &hydra::Group) -> Vec<usize> {
    group
        .actions
        .iter()
        .filter(|a| a.name.trim().eq_ignore_ascii_case("Disable Wnkavator"))
        .filter_map(|a| a.arg.trim().parse().ok())
        .collect()
}

fn markers() -> &'static Mutex<HashMap<String, Marker>> {
    hydra_runner::markers()
}

/// Every elevator package in the game, read once.
fn packages(
    install: &tor_vfs::Install,
    catalog: &swtor_world::catalog::PrototypeCatalog,
) -> &'static HashMap<i64, Package> {
    static PACKAGES: OnceLock<HashMap<i64, Package>> = OnceLock::new();
    PACKAGES.get_or_init(|| {
        let source = swtor_world::catalog::InstallSource { catalog, install };
        let all = elevators::read_packages(&source);
        info!("elevators: {} packages", all.len());
        all
    })
}

/// The elevator floor names and window titles from the install, read once.
fn elevator_strings(install: &tor_vfs::Install) -> &'static elevators::ElevatorStrings {
    static STRINGS: OnceLock<elevators::ElevatorStrings> = OnceLock::new();
    STRINGS.get_or_init(|| elevators::ElevatorStrings::load(install))
}

/// How black the screen is for an elevator, from 0 to 1.
pub fn fade_alpha() -> f32 {
    hydra_runner::fade_alpha()
}

/// The player used interactable `id`. When it is an elevator panel, its
/// window opens at the next frame and this returns true.
pub fn ask(id: u64) -> bool {
    let is_panel = PANELS
        .lock()
        .is_ok_and(|panels| panels.iter().any(|p| p.id == id));
    if is_panel && let Ok(mut used) = USED.lock() {
        *used = Some(id);
    }
    is_panel
}

/// The player clicked floor `n` (from 1) in the window.
pub fn pick(n: u32) {
    if let Ok(mut p) = PICKED.lock() {
        *p = Some(n);
    }
}

/// The window closed.
pub fn close() {
    if let Ok(mut c) = CLOSED.lock() {
        *c = true;
    }
}

/// A floor's label from its map page: the page's own name, numbered when
/// two floors share a page, else "Floor" and its number.
fn label_floors(pages: &[Option<String>]) -> Vec<String> {
    let mut counts: HashMap<&str, usize> = HashMap::new();
    for name in pages.iter().flatten() {
        *counts.entry(name.as_str()).or_default() += 1;
    }
    let mut seen: HashMap<&str, usize> = HashMap::new();
    pages
        .iter()
        .enumerate()
        .map(|(i, page)| match page {
            Some(name) if counts.get(name.as_str()).copied().unwrap_or(0) > 1 => {
                let n = seen.entry(name.as_str()).or_default();
                *n += 1;
                format!("{name} ({n})")
            }
            Some(name) => name.clone(),
            None => format!("Floor {}", i + 1),
        })
        .collect()
}

/// A record's last word as a title: `wonka_raid_entrance` is
/// "Raid Entrance". The words `wonka`, `wonkavator`, `wnk` and `inst` are
/// left out.
fn title_from_record(record: &str) -> String {
    let stem = record.rsplit('.').next().unwrap_or(record);
    let words: Vec<String> = stem
        .split('_')
        .filter(|w| !w.is_empty())
        .filter(|w| !matches!(*w, "wonka" | "wonkavator" | "wnk" | "inst"))
        .map(|w| {
            let mut c = w.chars();
            c.next()
                .map(|f| f.to_uppercase().collect::<String>() + c.as_str())
                .unwrap_or_default()
        })
        .collect();
    if words.is_empty() {
        "Elevator".into()
    } else {
        words.join(" ")
    }
}

/// Resolves the window title for an elevator panel from the `.stb` title
/// table first, then a matching map note, and finally the record name.
fn resolve_panel_title(
    strings: &elevators::ElevatorStrings,
    package: &Package,
    notes: &[swtor_world::map_notes::AreaNote],
    record: &str,
) -> String {
    package
        .title_string
        .and_then(|id| strings.title(id))
        .map(str::to_string)
        .or_else(|| {
            notes
                .iter()
                .filter(|n| n.metadata_int == Some(package.id))
                .find_map(|n| n.text.clone())
                .filter(|t| !t.trim().is_empty())
        })
        .unwrap_or_else(|| title_from_record(record))
}

/// Resolves each floor's display label from `.stb` floor names first, then
/// map page display names, then destination area names, and finally `"Floor N"`.
/// Identical labels on the same panel are numbered via [`label_floors`].
fn resolve_floor_names(
    strings: &elevators::ElevatorStrings,
    package: &Package,
    page_name: &dyn Fn(usize) -> Option<String>,
    dest_name: &dyn Fn(usize) -> Option<String>,
) -> Vec<String> {
    let raw: Vec<Option<String>> = package
        .floors
        .iter()
        .enumerate()
        .map(|(i, floor)| {
            floor
                .name_string
                .and_then(|id| strings.floor_name(id))
                .map(str::to_string)
                .or_else(|| page_name(i).filter(|s| !s.trim().is_empty()))
                .or_else(|| dest_name(i).filter(|s| !s.trim().is_empty()))
        })
        .collect();
    label_floors(&raw)
}

/// The elevator panels among area `here`'s placeables (`infos`, in the
/// order the area's interactables are made from them), each with its
/// placeable's index in `infos`. A panel needs a package with at least two
/// floors and a script. Reads the area's named markers for the "Teleport To"
/// of every placeable's script as well, also where no panel stands: a shuttle
/// or a switch can move the player too. [`set_markers`] takes them.
pub fn read(
    install: &tor_vfs::Install,
    catalog: &swtor_world::catalog::PrototypeCatalog,
    here: &str,
    parsed: Option<&swtor_world::areas::ParsedArea>,
    infos: &[swtor_story::placeables::PlaceableInfo],
) -> (Vec<(usize, Panel)>, HashMap<String, Marker>) {
    let all = packages(install, catalog);
    let strings = elevator_strings(install);
    let found: Vec<(
        usize,
        &swtor_story::placeables::PlaceableInfo,
        &Package,
        Arc<Script>,
    )> = infos
        .iter()
        .enumerate()
        .filter_map(|(i, info)| {
            let package = all.get(&info.elevator_package?)?;
            let script = info.script.clone()?;
            (package.floors.len() >= 2 && moves_the_player(&script))
                .then_some((i, info, package, script))
        })
        .collect();
    let teleports: Vec<String> = infos
        .iter()
        .filter_map(|info| info.script.as_deref())
        .flat_map(teleports_of)
        .collect();
    if found.is_empty() && teleports.is_empty() {
        return Default::default();
    }
    let owned;
    let parsed = match parsed.filter(|p| p.area_id == here) {
        Some(p) => Some(p),
        None => {
            owned = swtor_world::areas::ParsedArea::read(install, here).ok();
            owned.as_ref()
        }
    };
    // The markers serve any "Teleport To" an elevator's script names:
    // every named instance, and the instance ids (`wb.<id>`) and map notes
    // (`mpn.…`) the scripts name.
    let mut names = parsed.map(elevators::markers).unwrap_or_default();
    let notes = swtor_world::map_notes::load(install, catalog, here);
    if let Some(parsed) = parsed {
        let extra = elevators::resolve_targets(
            parsed,
            &names,
            &notes,
            teleports.iter().map(String::as_str),
        );
        names.extend(extra);
    }
    info!("elevators: {} markers in {here}", names.len());
    let markers = names;
    if found.is_empty() {
        return (Vec::new(), markers);
    }
    let ids: HashSet<u64> = found
        .iter()
        .flat_map(|(_, _, p, _)| p.floors.iter().filter_map(|f| f.panel))
        .collect();
    let places = parsed
        .map(|p| elevators::instance_places(p, &ids))
        .unwrap_or_default();
    let maps = here
        .parse::<u64>()
        .ok()
        .and_then(|n| swtor_world::minimap::AreaMaps::load(install, catalog, n));
    let mut out = Vec::new();
    for (index, info, package, script) in found {
        let title = resolve_panel_title(strings, package, &notes, &info.record);
        let panel_at: Vec<Option<[f32; 3]>> = package
            .floors
            .iter()
            .map(|f| f.panel.and_then(|id| places.get(&id).copied()))
            .collect();
        let names = resolve_floor_names(
            strings,
            package,
            &|i| {
                panel_at.get(i).copied().flatten().and_then(|at| {
                    let maps = maps.as_ref()?;
                    let page = maps.page_at(fmt_swtor::math::V3::from_array(at), None)?;
                    maps.pages.get(page)?.display_name.clone()
                })
            },
            &|i| destination_area_name(install, catalog, &script, i + 1, here),
        );
        let floors = names
            .into_iter()
            .zip(panel_at)
            .map(|(name, panel_at)| FloorLabel { name, panel_at })
            .collect();
        out.push((
            index,
            Panel {
                id: 0,
                record: info.record.clone(),
                at: info.position,
                script,
                title,
                floors,
            },
        ));
    }
    (out, markers)
}

/// Makes `names` the named places of the loaded area, which the actions
/// "Teleport To" of its scripts go to.
pub fn set_markers(names: HashMap<String, Marker>) {
    if let Ok(mut markers) = markers().lock() {
        *markers = names;
    }
}

/// The names of the areas `data/areas.txt` lists, by id, without the
/// "(Republic) " or "(Empire) " the list puts before some.
pub fn area_names() -> &'static HashMap<String, String> {
    static NAMES: OnceLock<HashMap<String, String>> = OnceLock::new();
    NAMES.get_or_init(|| {
        swtor_world::arealist::listed(&swtor_world::arealist::path())
            .map(|all| {
                all.into_iter()
                    .map(|a| {
                        let name = a
                            .name
                            .strip_prefix("(Republic) ")
                            .or_else(|| a.name.strip_prefix("(Empire) "))
                            .unwrap_or(&a.name)
                            .to_string();
                        (a.id, name)
                    })
                    .collect()
            })
            .unwrap_or_default()
    })
}

fn destination_area_name_with(
    script: &Script,
    n: usize,
    here: &str,
    resolve: &dyn Fn(&str) -> Option<crate::area_exits::Trip>,
    area_name: &dyn Fn(&str) -> Option<String>,
) -> Option<String> {
    let event = script.event_named(&elevators::floor_event(n))?;
    event
        .groups
        .iter()
        .flat_map(|g| g.actions.iter())
        .filter(|a| crate::area_exits::is_travel(&a.name))
        .filter_map(|a| resolve(&a.arg))
        .find(|t| t.area != here)
        .and_then(|t| area_name(&t.area))
}

/// The name of the area floor `n`'s event travels to, when one of its
/// groups travels to another area.
fn destination_area_name(
    install: &tor_vfs::Install,
    catalog: &swtor_world::catalog::PrototypeCatalog,
    script: &Script,
    n: usize,
    here: &str,
) -> Option<String> {
    destination_area_name_with(
        script,
        n,
        here,
        &|arg| crate::area_exits::resolve_trip(install, catalog, arg),
        &|id| area_names().get(id).cloned(),
    )
}

/// Whether a script's floor events ever move the player, with
/// "Teleport To" or a travel action. A cantina jukebox's songs use the same
/// window and the same floor events, but are no lift.
fn moves_the_player(script: &Script) -> bool {
    floor_actions(script).any(|a| {
        a.name.trim().eq_ignore_ascii_case("Teleport To") || crate::area_exits::is_travel(&a.name)
    })
}

/// Every action of every group of a script's floor events.
fn floor_actions(script: &Script) -> impl Iterator<Item = &Action> {
    script
        .events
        .iter()
        .filter(|e| elevators::floor_of_event(&e.name).is_some())
        .flat_map(|e| e.groups.iter().flat_map(|g| g.actions.iter()))
}

/// The "Teleport To" arguments of all of a script's events.
fn teleports_of(script: &Script) -> Vec<String> {
    script
        .events
        .iter()
        .flat_map(|e| e.groups.iter().flat_map(|g| g.actions.iter()))
        .filter(|a| a.name.trim().eq_ignore_ascii_case("Teleport To"))
        .map(|a| a.arg.clone())
        .collect()
}

/// Makes the placeables at `panels`' indexes into elevator panels, and the
/// loaded area's panels these. `first_id` is the interactable id of the
/// placeable at index 0, and `use_ms` gives each placeable's own use time.
pub fn install_panels(
    interactables: &mut [play::interact::Interactable],
    first_id: u64,
    panels: Vec<(usize, Panel)>,
    use_ms: &[Option<u64>],
) {
    if let Ok(mut off) = TURNED_OFF.lock() {
        off.clear();
    }
    let mut kept = Vec::new();
    for (index, mut panel) in panels {
        let Some(item) = interactables
            .iter_mut()
            .find(|i| i.id == first_id + index as u64)
        else {
            continue;
        };
        // A panel whose record names a speeder or a taxi is still a panel,
        // and a terminal's default use time is not its own.
        item.kind = play::interact::InteractableKind::Terminal;
        item.channel_ms = use_ms.get(index).copied().flatten().unwrap_or(0);
        item.name = panel.title.clone();
        panel.id = item.id;
        kept.push(panel);
    }
    info!("elevators: {} panels", kept.len());
    if let Ok(mut all) = PANELS.lock() {
        *all = kept;
    }
}

/// Whether the player is a Republic character, from character select.
pub fn player_is_republic() -> Option<bool> {
    let class = viewer::run_env::var("OPENHERO_CLASS").ok()?;
    Some(openhero_state::class_info(&class).republic)
}

/// Who a panel's script runs for: the player, on the panel itself.
fn panel_actors(panel: &Panel) -> hydra_runner::ActorContext {
    hydra_runner::ActorContext {
        self_actor: Some(panel.record.clone()),
        object_self: Some(panel.record.clone()),
        instigator: Some("player".to_string()),
        phase_owner: Some("player".to_string()),
        self_pos: Some(panel.at),
        ..Default::default()
    }
}

/// The group of `script`'s event `event` that runs for the player, picked as
/// the script runner picks it.
fn group_for(script: &Script, event: &str, ctx: &EvalContext) -> Option<hydra::Group> {
    hydra_runner::select_group_with_ctx(script, script.event_named(event)?, ctx).cloned()
}

/// The floors (from 1) the panel's "On Use" turns off with
/// "Disable Wnkavator".
fn disabled_floors(script: &Script, ctx: &EvalContext) -> HashSet<usize> {
    group_for(script, "On Use", ctx)
        .map(|g| floors_disabled_by(&g).into_iter().collect())
        .unwrap_or_default()
}

/// What the window shows for one floor.
#[derive(Debug, Clone, PartialEq)]
pub struct FloorRow {
    pub number: usize,
    pub name: String,
    pub mission: String,
    pub available: bool,
}

/// Data returned by [`try_open`] when a Flash HUD overlay is present to show
/// the elevator floor picker.
pub struct OpenedElevatorBoard {
    pub title: String,
    pub current: usize,
    pub rows: Vec<FloorRow>,
    pub window: ElevatorWindow,
}

fn floor_reachable_with(
    group: &hydra::Group,
    here: &str,
    marker_names: &HashSet<String>,
    resolve: &dyn Fn(&str) -> Option<crate::area_exits::Trip>,
    exists: &dyn Fn(&str) -> bool,
) -> bool {
    group.actions.iter().all(|a| {
        if a.name.trim().eq_ignore_ascii_case("Teleport To") {
            marker_names.contains(&a.arg.trim().to_ascii_lowercase())
        } else if crate::area_exits::is_travel(&a.name) {
            resolve(&a.arg).is_some_and(|t| t.area == here || exists(&t.area))
        } else {
            true
        }
    })
}

/// The rows of `panel`'s window for the player, and the floor they stand
/// on (from 1, 0 when none).
fn rows_for(
    panel: &Panel,
    here: &str,
    ctx: &EvalContext,
    missions: Option<&swtor_story::quests::Missions>,
    install: &tor_vfs::Install,
    catalog: &swtor_world::catalog::PrototypeCatalog,
    marker_names: &HashSet<String>,
) -> (Vec<FloorRow>, usize) {
    let at = Vec3::from(panel.at);
    let current = panel
        .floors
        .iter()
        .enumerate()
        .filter_map(|(i, f)| Some((i + 1, Vec3::from(f.panel_at?).distance(at))))
        .filter(|(_, d)| *d < SAME_PANEL_M)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map_or(0, |(n, _)| n);
    let mut disabled = disabled_floors(&panel.script, ctx);
    disabled.extend(turned_off(&panel.script, &panel.record));
    let rows = panel
        .floors
        .iter()
        .enumerate()
        .map(|(i, floor)| {
            let number = i + 1;
            let group = group_for(&panel.script, &elevators::floor_event(number), ctx);
            // A floor leads somewhere when its event's group can run, and
            // its marker or its area is there to arrive at.
            let reachable = group.as_ref().is_some_and(|g| {
                floor_reachable_with(
                    g,
                    here,
                    marker_names,
                    &|arg| crate::area_exits::resolve_trip(install, catalog, arg),
                    &|area| crate::area_exits::area_exists(install, area),
                )
            });
            // The mission a floor's ride would move on, as its note.
            let mission = group
                .as_ref()
                .and_then(|g| {
                    let missions = missions?;
                    g.sets().into_iter().find_map(|(quest, variable)| {
                        missions
                            .waits_on_hook(&ctx.log, &quest, &variable)
                            .then(|| missions.find(&quest).and_then(|m| m.title.clone()))
                            .flatten()
                    })
                })
                .unwrap_or_default();
            FloorRow {
                number,
                name: floor.name.clone(),
                mission,
                available: number == current || (reachable && !disabled.contains(&number)),
            }
        })
        .collect();
    (rows, current)
}

/// The window open for a panel.
#[derive(Resource)]
pub struct ElevatorWindow {
    panel: u64,
    current: usize,
    available: Vec<bool>,
    /// The area it was opened in.
    area: String,
}

/// Opens the window when the player uses a panel: one button per floor,
/// the floor they stand on marked.
#[allow(clippy::too_many_arguments)]
pub fn try_open(
    commands: &mut Commands,
    game: &mut Game,
    index: &mut crate::QuestIndex,
    area: Option<&viewer::AreaPlay>,
    install: Option<&viewer::SharedInstall>,
    catalog: Option<&viewer::SharedCatalog>,
    has_flash_overlay: bool,
    has_window: bool,
    has_run: bool,
) -> Option<OpenedElevatorBoard> {
    let id = USED.lock().ok().and_then(|mut u| u.take())?;
    if has_window || has_run {
        return None;
    }
    let (Some(area), Some(install), Some(catalog)) = (area, install, catalog) else {
        return None;
    };
    let panel = PANELS
        .lock()
        .ok()
        .and_then(|all| all.iter().find(|p| p.id == id).cloned())?;
    let marker_names: HashSet<String> = markers()
        .lock()
        .map(|m| m.keys().cloned().collect())
        .unwrap_or_default();
    let ctx = EvalContext::in_play(game, &area.id, panel_actors(&panel));
    let (rows, current) = rows_for(
        &panel,
        &area.id,
        &ctx,
        index.loaded(),
        &install.0,
        &catalog.0,
        &marker_names,
    );
    info!(
        "elevators: {} ({}) open at floor {current}: {:?}",
        panel.title,
        panel.record,
        rows.iter()
            .map(|r| format!(
                "{} {}{}",
                r.number,
                r.name,
                if r.available { "" } else { " (off)" }
            ))
            .collect::<Vec<_>>()
    );
    if has_flash_overlay {
        let window = ElevatorWindow {
            panel: panel.id,
            current,
            available: rows.iter().map(|r| r.available).collect(),
            area: area.id.clone(),
        };
        return Some(OpenedElevatorBoard {
            title: panel.title.clone(),
            current,
            rows,
            window,
        });
    }
    // With no HUD movie to pick from, the next floor that leads somewhere
    // is taken.
    let next = (1..=rows.len())
        .map(|k| (current + k - 1) % rows.len() + 1)
        .find(|n| *n != current && rows[n - 1].available);
    match next {
        Some(n) => {
            game.log
                .push(format!("{}: going to {}", panel.title, rows[n - 1].name));
            start_floor(commands, &panel, n, &ctx, &area.id);
        }
        None => game.log.push(format!("{} goes nowhere now", panel.title)),
    }
    None
}

/// Non-Flash fallback system for opening an elevator panel.
pub fn open_fallback(
    mut commands: Commands,
    mut game: ResMut<Game>,
    mut index: ResMut<crate::QuestIndex>,
    area: Option<Res<viewer::AreaPlay>>,
    install: Option<Res<viewer::SharedInstall>>,
    catalog: Option<Res<viewer::SharedCatalog>>,
    window: Option<Res<ElevatorWindow>>,
    run: Option<Res<hydra_runner::HydraRun>>,
) {
    let _ = try_open(
        &mut commands,
        &mut game,
        &mut index,
        area.as_deref(),
        install.as_deref(),
        catalog.as_deref(),
        false,
        window.is_some(),
        run.is_some_and(|run| run.busy()),
    );
}

/// Takes the floor the player clicked, or the window's closing.
pub fn choose(
    mut commands: Commands,
    mut game: ResMut<Game>,
    area: Option<Res<viewer::AreaPlay>>,
    window: Option<Res<ElevatorWindow>>,
) {
    let picked = PICKED.lock().ok().and_then(|mut p| p.take());
    let closed = CLOSED
        .lock()
        .map(|mut c| std::mem::take(&mut *c))
        .unwrap_or(false);
    let Some(window) = window else { return };
    let here = area.as_ref().map(|a| a.id.clone()).unwrap_or_default();
    // A window left behind by an area change goes.
    if window.area != here {
        commands.remove_resource::<ElevatorWindow>();
        return;
    }
    if let Some(n) = picked.map(|n| n as usize)
        && n != window.current
        && window.available.get(n.wrapping_sub(1)).copied() == Some(true)
        && let Some(panel) = PANELS
            .lock()
            .ok()
            .and_then(|all| all.iter().find(|p| p.id == window.panel).cloned())
    {
        let ctx = EvalContext::in_play(&game, &here, panel_actors(&panel));
        info!("elevators: {} to floor {n}", panel.title);
        game.log.push(format!(
            "{}: going to {}",
            panel.title,
            panel.floors[n - 1].name
        ));
        start_floor(&mut commands, &panel, n, &ctx, &here);
        commands.remove_resource::<ElevatorWindow>();
        return;
    }
    if closed {
        commands.remove_resource::<ElevatorWindow>();
    }
}

/// Starts floor `n`'s event of `panel`'s script.
fn start_floor(_commands: &mut Commands, panel: &Panel, n: usize, ctx: &EvalContext, here: &str) {
    let Some(group) = group_for(&panel.script, &elevators::floor_event(n), ctx) else {
        info!("elevators: {} floor {n}: no group holds", panel.record);
        return;
    };
    hydra_runner::enqueue_script_actions(
        &panel.title,
        Some(&panel.script.name),
        group.actions,
        here,
        true,
        None,
        panel_actors(panel),
    );
}

/// Runs the floor's sequence via the shared Hydra runner.
pub fn run(world: &mut World) {
    hydra_runner::run(world);
}

/// Keeps the player still while a floor's sequence runs.
pub fn hold_still(run: Option<Res<hydra_runner::HydraRun>>, game: ResMut<Game>) {
    hydra_runner::hold_still(run, game);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn floors_take_their_pages_names_numbered_when_shared() {
        let pages = vec![
            Some("Operations Control".to_string()),
            Some("Public Boss".to_string()),
            Some("Public Boss".to_string()),
            None,
        ];
        assert_eq!(
            label_floors(&pages),
            [
                "Operations Control",
                "Public Boss (1)",
                "Public Boss (2)",
                "Floor 4"
            ]
        );
    }

    #[test]
    fn titles_come_from_the_records_last_word() {
        assert_eq!(
            title_from_record("plc.daily_area.iokath.wonka_raid_entrance"),
            "Raid Entrance"
        );
        assert_eq!(title_from_record("plc.x.wnk"), "Elevator");
    }

    #[test]
    fn a_script_turns_a_floor_off_outside_on_use() {
        let _guard = hydra_runner::test_guard();
        let off = |event: &str, floor: &str| hydra::Event {
            name: event.into(),
            groups: vec![hydra::Group {
                actions: vec![Action {
                    name: "Disable Wnkavator".into(),
                    arg: floor.into(),
                    ..Default::default()
                }],
                ..Default::default()
            }],
            ..Default::default()
        };
        let script = Script {
            name: "hyd.test.inst_elevator_panel".into(),
            events: vec![off("On Use", "1"), off("On Custom:Close", "2")],
            ..Default::default()
        };
        assert!(turned_off(&script, "plc.test.panel").is_empty());
        // The runner sends both. Floor 1 is judged again at each use.
        turn_off_floor("hyd.test.inst_elevator_panel", 1);
        turn_off_floor("HYD.test.inst_elevator_panel", 2);
        turn_off_floor("plc.test.other_panel", 3);
        assert_eq!(
            turned_off(&script, "plc.test.panel"),
            HashSet::from([2usize])
        );
        install_panels(&mut [], 0, vec![], &[]);
        assert!(turned_off(&script, "plc.test.panel").is_empty());
    }

    fn panel(script: Script) -> Panel {
        Panel {
            id: 1,
            record: "plc.test.panel".into(),
            at: [0.0; 3],
            script: Arc::new(script),
            title: "Lift".into(),
            floors: vec![],
        }
    }

    #[test]
    fn a_floors_items_and_level_decide_like_any_script() {
        let floor = |op: &str, value: &str, floor: &str| hydra::Group {
            conditions: vec![hydra::Condition {
                op: op.into(),
                value: value.into(),
                ..Default::default()
            }],
            actions: vec![Action {
                name: "Disable Wnkavator".into(),
                arg: floor.into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        let script = Script {
            name: "hyd.test.inst_lift".into(),
            events: vec![hydra::Event {
                name: "On Use".into(),
                groups: vec![
                    floor("Has Item", "itm.key", "1"),
                    floor("Is Level", "50", "2"),
                ],
                ..Default::default()
            }],
            ..Default::default()
        };
        let mut ctx = EvalContext {
            level: 50,
            ..Default::default()
        };
        assert_eq!(disabled_floors(&script, &ctx), HashSet::from([2usize]));
        ctx.inventory_items.push("itm.key".into());
        assert_eq!(disabled_floors(&script, &ctx), HashSet::from([1usize]));
        ctx = EvalContext::default();
        assert!(disabled_floors(&script, &ctx).is_empty());
    }

    #[test]
    fn a_floors_actions_carry_their_scripts_name() {
        let _guard = hydra_runner::test_guard();
        let _ = hydra_runner::take_queued();
        let script = Script {
            name: "hyd.test.inst_lift".into(),
            events: vec![hydra::Event {
                name: elevators::floor_event(2),
                groups: vec![hydra::Group {
                    actions: vec![Action {
                        name: "Take Quest Item".into(),
                        arg: "key".into(),
                        ..Default::default()
                    }],
                    ..Default::default()
                }],
                ..Default::default()
            }],
            ..Default::default()
        };
        let mut queue = bevy::ecs::world::CommandQueue::default();
        let world = World::new();
        let mut commands = Commands::new(&mut queue, &world);
        start_floor(
            &mut commands,
            &panel(script),
            2,
            &EvalContext::default(),
            "1",
        );
        assert_eq!(
            hydra_runner::take_queued(),
            [("hyd.test.inst_lift".to_string(), "key".to_string())]
        );
    }

    #[test]
    fn shuttle_floors_resolve_esseles_via_resolved_trip() {
        let fleet = "4611686198204660000";
        let esseles = "4611686033507370314";
        let esseles_lobby = "4611686038902870211";
        let script = Script {
            name: "hyd.location.ship.planet_transition.inst_shuttle_esseles".into(),
            events: vec![
                hydra::Event {
                    name: "On Custom:Floor_1".into(),
                    actions: vec![],
                    groups: vec![hydra::Group {
                        actions: vec![Action {
                            name: "Travel To".into(),
                            arg: fleet.into(),
                            subject: None,
                            ..Default::default()
                        }],
                        ..Default::default()
                    }],
                    ..Default::default()
                },
                hydra::Event {
                    name: "On Custom:Floor_2".into(),
                    actions: vec![],
                    groups: vec![hydra::Group {
                        actions: vec![Action {
                            name: "Travel To".into(),
                            arg: esseles_lobby.into(),
                            subject: None,
                            ..Default::default()
                        }],
                        ..Default::default()
                    }],
                    ..Default::default()
                },
            ],
            toolbox: vec![],
            ..Default::default()
        };
        let resolve = |arg: &str| {
            let area = if arg == esseles_lobby { esseles } else { arg };
            Some(crate::area_exits::Trip {
                area: area.to_string(),
                path: None,
            })
        };
        let names = |id: &str| (id == esseles).then(|| "The Esseles".to_string());
        assert_eq!(
            destination_area_name_with(&script, 2, fleet, &resolve, &names).as_deref(),
            Some("The Esseles")
        );
        let markers = HashSet::new();
        let exists = |id: &str| id == esseles || id == fleet;
        assert!(floor_reachable_with(
            &script.events[1].groups[0],
            fleet,
            &markers,
            &resolve,
            &exists,
        ));
    }

    fn build_stb(rows: &[(u64, &str)]) -> Vec<u8> {
        let header_size = 7usize;
        let entry_size = 26usize;
        let mut out = vec![1, 0, 0];
        out.extend((rows.len() as u32).to_le_bytes());
        let mut offset = header_size + rows.len() * entry_size;
        for (id, text) in rows {
            out.extend(id.to_le_bytes());
            out.extend([65u8, 1u8]);
            out.extend(1.0f32.to_le_bytes());
            let len = text.len() as u32;
            out.extend(len.to_le_bytes());
            out.extend((offset as u32).to_le_bytes());
            out.extend(len.to_le_bytes());
            offset += text.len();
        }
        for (_, text) in rows {
            out.extend(text.as_bytes());
        }
        out
    }

    #[test]
    fn panel_title_and_floors_resolve_stb_first_then_fall_back() {
        let floors_stb = build_stb(&[
            ((0x2f638u64 << 32) | 11, "Trooper Airlock"),
            ((0x2f638u64 << 32) | 83, "Okara Droid Factory"),
            ((0x2f638u64 << 32) | 99, "   "),
        ]);
        let titles_stb = build_stb(&[
            ((0x361bdu64 << 32) | 3, "Airlock"),
            ((0x361bdu64 << 32) | 5, ""),
        ]);
        let strings =
            elevators::ElevatorStrings::from_stb_bytes(Some(&floors_stb), Some(&titles_stb));

        let pkg = Package {
            id: 42,
            title_string: Some(3),
            floors: vec![
                elevators::Floor {
                    name_string: Some(11),
                    description_string: Some(1),
                    panel: None,
                },
                elevators::Floor {
                    name_string: Some(99),
                    description_string: None,
                    panel: None,
                },
                elevators::Floor {
                    name_string: Some(5000),
                    description_string: None,
                    panel: None,
                },
                elevators::Floor {
                    name_string: None,
                    description_string: None,
                    panel: None,
                },
            ],
        };
        let notes = vec![swtor_world::map_notes::AreaNote {
            id: 1,
            at: [0.0; 3],
            pages: vec![],
            record: "mpn.test".into(),
            icon: String::new(),
            hidden: false,
            hidden_on_minimap: false,
            offmap_arrow: false,
            breadcrumb_only: false,
            do_not_breadcrumb: false,
            show_ghosted: false,
            rotation_y: 0.0,
            text: Some("Note Lift".into()),
            taxi: None,
            link_area: None,
            link_map: None,
            metadata_int: Some(42),
            metadata_id: None,
        }];
        assert_eq!(
            resolve_panel_title(&strings, &pkg, &notes, "plc.x.wonka_hangar"),
            "Airlock"
        );

        let missing_title_pkg = Package {
            title_string: Some(5),
            ..pkg.clone()
        };
        assert_eq!(
            resolve_panel_title(&strings, &missing_title_pkg, &notes, "plc.x.wonka_hangar"),
            "Note Lift"
        );
        assert_eq!(
            resolve_panel_title(&strings, &missing_title_pkg, &[], "plc.x.wonka_hangar"),
            "Hangar"
        );

        let resolved = resolve_floor_names(
            &strings,
            &pkg,
            &|i| match i {
                0 => Some("Ignored Page".into()),
                1 => Some("Command Deck".into()),
                _ => None,
            },
            &|i| match i {
                2 => Some("The Esseles".into()),
                _ => None,
            },
        );
        assert_eq!(
            resolved,
            vec!["Trooper Airlock", "Command Deck", "The Esseles", "Floor 4",]
        );
    }

    #[test]
    fn duplicate_stb_floor_names_are_numbered_only_when_repeated() {
        let floors_stb = build_stb(&[
            ((0x2f638u64 << 32) | 1, "Level 1"),
            ((0x2f638u64 << 32) | 2, "Level 2"),
        ]);
        let strings = elevators::ElevatorStrings::from_stb_bytes(Some(&floors_stb), None);
        let pkg = Package {
            id: 7,
            title_string: None,
            floors: vec![
                elevators::Floor {
                    name_string: Some(1),
                    description_string: None,
                    panel: None,
                },
                elevators::Floor {
                    name_string: Some(2),
                    description_string: None,
                    panel: None,
                },
                elevators::Floor {
                    name_string: Some(1),
                    description_string: None,
                    panel: None,
                },
            ],
        };
        let resolved = resolve_floor_names(&strings, &pkg, &|_| None, &|_| None);
        assert_eq!(resolved, vec!["Level 1 (1)", "Level 2", "Level 1 (2)"]);
    }
}
