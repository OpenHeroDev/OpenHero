//! SWTOR's mission markers over NPCs, drawn with SWTOR's own pictures. An NPC
//! who would give the player a mission carries the picture of that kind of
//! mission: purple for a class story, gold for most others. The NPC a held
//! mission sends the player to talk to ("Speak to Derrin Weller") carries the
//! same picture with a green triangle in it, as long as that task is open. An
//! NPC whose mission the player is up to three levels too low for carries a
//! grey one. The map and the minimap take their icons from here too.

use std::collections::{HashMap, HashSet};

use bevy::prelude::*;
use fmt_swtor::qst::MarkerKind;
use swtor_world::quests::{Mission, Objective};

use crate::{Game, QuestIndex};

/// What an NPC's marker says.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Marker {
    /// A held mission's open task is to talk to this NPC.
    Talk(MarkerKind),
    /// The NPC would give the player a mission.
    Offer(MarkerKind),
    /// The NPC has a mission for the player, who is a few levels too low.
    Later,
}

/// How many levels too low the player may be for a mission whose giver
/// carries the grey marker. Further below, the giver carries none.
const LATER_LEVELS: i64 = 3;

/// The marker an NPC carries, from the tasks an interaction with it would
/// tick (`objectives`): one on the step its mission is at and not done yet.
/// A task its death also ticks (`kills`, "Defeat Flesh Raiders") is a foe to
/// fight, not someone to talk to, and SWTOR marks no foe overhead. A class
/// mission's marker wins over another's ([`MarkerKind::or`]).
pub(crate) fn marker_for<'a>(
    objectives: &[Objective],
    kills: &[Objective],
    mission: impl Fn(usize) -> Option<&'a Mission>,
    log: &sim::quests::Log,
) -> Option<Marker> {
    let mut found: Option<MarkerKind> = None;
    for o in objectives {
        if kills.contains(o) {
            continue;
        }
        let Some(m) = mission(o.mission) else {
            continue;
        };
        if m.hidden || log.step(m.id) != Some(o.step) {
            continue;
        }
        // A task with something to defeat names its foe's spawner to use
        // too ("Defeat Devotek" lists `devotek_armed`): no marker either.
        if m.tasks_at(o.step)
            .iter()
            .any(|t| t.key == o.key && !t.kills.is_empty())
        {
            continue;
        }
        if o.count > 0 && log.task_count(m.id, o.key) >= o.count {
            continue;
        }
        found = Some(found.map_or(m.marker, |kind| kind.or(m.marker)));
    }
    found.map(Marker::Talk)
}

/// Whether a mission an NPC offers can be shown as one: not a hidden one, nor
/// one the player has taken since the offers were last worked out.
fn shows_as_offered(m: &Mission, log: &sim::quests::Log) -> bool {
    !m.hidden && !matches!(log.progress(m.id), Some(sim::quests::Progress::At(_)))
}

/// The first of the missions an NPC offers that a character of `level` can
/// take now.
pub(crate) fn first_open<'a>(
    offered: &[&'a Mission],
    log: &sim::quests::Log,
    level: i64,
) -> Option<&'a Mission> {
    offered
        .iter()
        .copied()
        .find(|m| shows_as_offered(m, log) && m.min_level.is_none_or(|min| min <= level))
}

/// The marker of an NPC who offers the missions `offered`
/// ([`crate::map_givers`]) to a character of `level`.
pub(crate) fn offer_marker(
    offered: &[&Mission],
    log: &sim::quests::Log,
    level: i64,
) -> Option<Marker> {
    let mut open: Option<MarkerKind> = None;
    let mut later = false;
    for m in offered.iter().filter(|m| shows_as_offered(m, log)) {
        let short = m.min_level.unwrap_or(0) - level;
        if short <= 0 {
            open = Some(open.map_or(m.marker, |kind| kind.or(m.marker)));
        } else if short <= LATER_LEVELS {
            later = true;
        }
    }
    open.map(Marker::Offer).or(later.then_some(Marker::Later))
}

/// One picture of a marker.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Layer {
    /// Its file's name in the game's folder of symbols.
    picture: &'static str,
    /// Its width, in marker widths.
    size: f32,
    /// How far right of the marker's centre and above it, in marker widths.
    at: Vec2,
}

impl Layer {
    fn whole(picture: &'static str) -> Self {
        Self {
            picture,
            size: 1.0,
            at: Vec2::ZERO,
        }
    }

    /// A small sign at the marker's upper right corner. The size and the place
    /// are those of the game's own particle: a third of the triangle's width,
    /// with its centre three of its half widths right and two up.
    fn badge(picture: &'static str) -> Self {
        Self {
            picture,
            size: 0.33,
            at: Vec2::new(0.49, 0.33),
        }
    }

    fn path(&self) -> String {
        format!("/resources/art/fx/texture/symbol/{}.dds", self.picture)
    }
}

impl Marker {
    /// SWTOR's pictures for it, back to front. The game picks an overhead
    /// effect by the mission's kind and by what the NPC has for the player
    /// (`art/fx/fxspec/worlddesign/quests/icon_overhead_*`), and these are the
    /// pictures those effects draw over the NPC's `nameplate` bone.
    fn layers(self) -> Vec<Layer> {
        const GOLD: &str = "quest_icon_available_02";
        let (kind, talk) = match self {
            Marker::Later => return vec![Layer::whole("quest_icon_unavailable")],
            // These two have a finished picture of their own.
            Marker::Talk(MarkerKind::Standard) => {
                return vec![Layer::whole("quest_icon_complete")];
            }
            Marker::Talk(MarkerKind::Story) => {
                return vec![Layer::whole("quest_icon_story_complete")];
            }
            Marker::Talk(kind) => (kind, true),
            Marker::Offer(kind) => (kind, false),
        };
        let (base, badge) = match kind {
            MarkerKind::Standard => (GOLD, None),
            MarkerKind::Story => ("quest_icon_story", None),
            // "Unavailable" is only in the name: the effect of a mission that
            // can be taken draws this gold picture.
            MarkerKind::Repeatable => ("quest_icon_repeatablenew_unavailable_02", None),
            MarkerKind::Exploration => ("quest_icon_optional_available_02", None),
            MarkerKind::Pvp => ("quest_icon_pvp_available_02", None),
            MarkerKind::Onboarding => (GOLD, Some("icon_quest_plus")),
            MarkerKind::WorldArc => (GOLD, Some("icon_quest_worldarc")),
        };
        let mut layers = vec![Layer::whole(base)];
        if talk {
            layers.push(Layer::whole("quest_icon_complete_triangle_02"));
        }
        layers.extend(badge.map(Layer::badge));
        layers
    }

    /// The map's icon for it (a frame of the HUD's `MapIcon`). The map shows
    /// nobody the player is too low for.
    pub(crate) fn map_frame(self) -> Option<String> {
        match self {
            Marker::Talk(kind) => Some(format!("QuestNpcEnd{}", map_suffix(kind))),
            Marker::Offer(kind) => Some(format!("QuestNpcGrant{}", map_suffix(kind))),
            Marker::Later => None,
        }
    }
}

/// What the HUD's icon names end on for a kind of mission.
pub(crate) fn map_suffix(kind: MarkerKind) -> &'static str {
    match kind {
        MarkerKind::Standard => "",
        MarkerKind::Story => "Story",
        MarkerKind::Repeatable => "Repeat",
        MarkerKind::Exploration => "Exploration",
        MarkerKind::Pvp => "PVP",
        MarkerKind::Onboarding => "Onboard",
        MarkerKind::WorldArc => "WorldArc",
    }
}

/// How wide the marker is, in metres.
const MARKER_SIZE: f32 = 0.48;

/// What a marker stands over.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Over {
    /// Someone's body, which it follows.
    Body(Entity),
    /// An object, such as a mission board: the marker's own place.
    Object(Vec3),
}

/// One marker on show. Its pictures are its children.
#[derive(Component)]
pub(crate) struct MarkerQuad {
    over: Over,
}

/// A marker on show, and what it stands over.
struct Shown {
    marker: Marker,
    over: Over,
    entity: Entity,
}

/// The markers on show, by the key of the NPC's placed copy
/// ([`swtor_world::phases::copy_key`]), as two mission boards can share a
/// name. The material of each picture is kept once it is read, for each place
/// in a marker's order.
#[derive(Resource, Default)]
pub(crate) struct MissionMarkers {
    shown: HashMap<String, Shown>,
    materials: HashMap<(&'static str, usize), Option<Handle<StandardMaterial>>>,
    quad: Option<Handle<Mesh>>,
}

impl MissionMarkers {
    /// The spawner and the place of every object that has a mission to offer.
    pub(crate) fn offering_objects(&self, npcs: &[viewer::Npc]) -> Vec<(String, Vec3)> {
        let offers = |shown: &Shown| {
            matches!(shown.over, Over::Object(_)) && matches!(shown.marker, Marker::Offer(_))
        };
        if !self.shown.values().any(offers) {
            return Vec::new();
        }
        npcs.iter()
            .filter(|npc| {
                self.shown
                    .get(&swtor_world::phases::copy_key(&npc.record, npc.position))
                    .is_some_and(offers)
            })
            .map(|npc| (npc.record.clone(), crate::to_bevy(npc.position)))
            .collect()
    }
}

/// An object's own place is this near the place of its spawner, in metres.
pub(crate) const SAME_PLACE_M: f32 = 1.0;

/// How far above an object's top its marker hangs, in metres (an estimate).
const ABOVE_OBJECT: f32 = 0.5;

/// Where the marker of `npc` hangs when it is an object that gives missions (a
/// mission board, a datapad), or `None` when it is a character.
fn over_object(
    npc: &viewer::Npc,
    placeables: &openhero_state::phases::PhasedPlaceables,
    objects: &[play::interact::Interactable],
) -> Option<Vec3> {
    let placed = placeables
        .spawned_by
        .values()
        .flatten()
        .any(|names| names.contains(&npc.record));
    if !placed {
        return None;
    }
    let at = crate::to_bevy(npc.position);
    let top = objects
        .iter()
        .filter(|o| !o.phased_out && Vec3::from(o.position).distance(at) <= SAME_PLACE_M)
        .filter_map(|o| o.bounds)
        .map(|b| {
            let turn = Quat::from_array(b.rotation);
            let (low, high) = (Vec3::from(b.local_min), Vec3::from(b.local_max));
            let reach = (turn.inverse() * Vec3::Y).abs().dot((high - low) * 0.5);
            b.origin[1] + (turn * ((low + high) * 0.5)).y + reach
        })
        .reduce(f32::max)
        .unwrap_or(at.y + viewer_bodies::fx::NAMEPLATE_HEIGHT);
    Some(Vec3::new(at.x, top + ABOVE_OBJECT, at.z))
}

/// Puts each marker over its NPC once the NPC is dressed, and takes it off
/// when the task is done or the offer is gone. None show while a conversation
/// plays.
#[allow(clippy::too_many_arguments)]
pub(crate) fn sync_mission_markers(
    mut commands: Commands,
    game: Res<Game>,
    mut index: ResMut<QuestIndex>,
    install: Option<Res<viewer::SharedInstall>>,
    mut markers: ResMut<MissionMarkers>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut images: ResMut<Assets<Image>>,
    bodies: Query<(
        Entity,
        &viewer_bodies::SkinnedBody,
        &GlobalTransform,
        &Visibility,
    )>,
    aliases: Option<Res<viewer_bodies::SpeakerAliases>>,
    givers: Option<Res<crate::map_givers::MissionGivers>>,
    placeables: Option<Res<openhero_state::phases::PhasedPlaceables>>,
    mut since_talk: Local<u8>,
) {
    // For a few frames after a conversation closes its "speak to" task has
    // not ticked yet (`story::follow_conversations` does that after it).
    if game.talk.is_some() {
        *since_talk = 4;
    }
    let talking = *since_talk > 0;
    *since_talk = since_talk.saturating_sub(1);
    let mut wanted: HashMap<String, (Marker, &viewer::Npc)> = HashMap::new();
    if !talking && let Some(missions) = index.loaded() {
        let log = &game.world.quests;
        let level = i64::from(game.player_level.max(1));
        for npc in game.npcs.iter().filter(|n| !n.phased_out) {
            let marker = marker_for(
                missions.talks(&npc.record),
                missions.kills(&npc.record),
                |i| missions.by_index(i),
                log,
            )
            .or_else(|| {
                let offered: Vec<&Mission> = givers
                    .as_deref()?
                    .offers(npc)
                    .iter()
                    .filter_map(|q| missions.get(*q))
                    .collect();
                offer_marker(&offered, log, level)
            });
            if let Some(marker) = marker {
                let key = swtor_world::phases::copy_key(&npc.record, npc.position);
                wanted.insert(key, (marker, npc));
            }
        }
    }
    markers.shown.retain(|key, shown| {
        // A body that went away and came back is another one.
        let stands = match shown.over {
            Over::Body(body) => bodies.contains(body),
            Over::Object(_) => true,
        };
        let keep = stands && wanted.get(key).map(|w| w.0) == Some(shown.marker);
        if !keep {
            commands.entity(shown.entity).try_despawn();
        }
        keep
    });
    let Some(install) = install else {
        return;
    };
    for (key, (marker, npc)) in wanted {
        if markers.shown.contains_key(&key) {
            continue;
        }
        let name = npc.name.as_str();
        let at = crate::to_bevy(npc.stands_at());
        // Not dressed yet: the next frame looks again. A look placed twice
        // at one spot is drawn under the first spawner's name. Of the bodies
        // drawn under that name, the one shown standing nearest the NPC's
        // spawner: another spawner's body drawn under the same name (the
        // Sith Warrior's other Overseer Tremels, hidden by phasing) put the
        // marker beside him.
        let drawn_as = aliases
            .as_ref()
            .and_then(|a| a.0.get(name))
            .map_or(name, String::as_str);
        let body = bodies
            .iter()
            .filter(|(_, skinned, _, _)| skinned.spawner.as_deref() == Some(drawn_as))
            .min_by(|a, b| {
                let rank = |(_, _, place, shown): &(
                    Entity,
                    &viewer_bodies::SkinnedBody,
                    &GlobalTransform,
                    &Visibility,
                )| {
                    let hidden = matches!(**shown, Visibility::Hidden);
                    (hidden, place.translation().distance(at))
                };
                let (ha, da) = rank(a);
                let (hb, db) = rank(b);
                ha.cmp(&hb).then(da.total_cmp(&db))
            })
            .map(|(body, _, _, _)| body);
        // Upright over the body, above its name, where the game hangs its
        // `nameplate` effects: the `NamePlate` bone itself hangs from the
        // hips and swings aside with a pose (Overseer Tremel's arms-crossed
        // stance put the marker about 2 m off him).
        let over = match body {
            Some(body) => Over::Body(body),
            // The game marks an object for the missions it offers only, not
            // for those it takes part in.
            None if matches!(marker, Marker::Talk(_)) => continue,
            None => {
                let object = placeables
                    .as_deref()
                    .and_then(|p| over_object(npc, p, &game.interactables));
                match object {
                    Some(place) => Over::Object(place),
                    None => continue,
                }
            }
        };
        let mut pictures = Vec::new();
        for (order, layer) in marker.layers().into_iter().enumerate() {
            let material = markers
                .materials
                .entry((layer.picture, order))
                .or_insert_with(|| {
                    let picture = install
                        .0
                        .read(&layer.path())
                        .and_then(Result::ok)
                        .ok_or_else(|| "not in the install".to_string())
                        .and_then(|bytes| viewer::dds::image(&bytes));
                    match picture {
                        Ok(image) => Some(materials.add(StandardMaterial {
                            base_color_texture: Some(images.add(image)),
                            alpha_mode: AlphaMode::Blend,
                            unlit: true,
                            double_sided: true,
                            cull_mode: None,
                            // The pictures lie in one plane, so this is what
                            // draws the later ones over the first.
                            depth_bias: order as f32,
                            ..default()
                        })),
                        Err(why) => {
                            warn!("mission marker: {}: {why}", layer.path());
                            None
                        }
                    }
                })
                .clone();
            pictures.extend(material.map(|m| (layer, m)));
        }
        if pictures.is_empty() {
            continue;
        }
        let quad = markers
            .quad
            .get_or_insert_with(|| meshes.add(Rectangle::new(MARKER_SIZE, MARKER_SIZE)))
            .clone();
        let entity = commands
            .spawn((
                Transform::default(),
                Visibility::Hidden,
                MarkerQuad { over },
            ))
            .with_children(|parent| {
                for (layer, material) in pictures {
                    parent.spawn((
                        Mesh3d(quad.clone()),
                        MeshMaterial3d(material),
                        Transform::from_translation((layer.at * MARKER_SIZE).extend(0.0))
                            .with_scale(Vec3::splat(layer.size)),
                        bevy::light::NotShadowCaster,
                    ));
                }
            })
            .id();
        info!("mission marker: {marker:?} over {name}");
        markers.shown.insert(
            key,
            Shown {
                marker,
                over,
                entity,
            },
        );
    }
}

/// How near the player a band a step brings in must stand to come in
/// fighting (an estimate: the cavern's band stands about 20 m from Callef).
const ENGAGE_ON_SHOW_CM: i64 = 4000;

/// SWTOR's phasing: the spawners a mission's steps show or hide come and go
/// with the player's step (Benor Unaw captured, then freed; Derrin Weller
/// gone once the Gnarls call comes; Callef's band only while you hunt it).
/// Worked out again when the log, the area's NPCs or its foes change. A
/// hidden NPC's body is hidden and it can't be talked to; a hidden foe is
/// parked out of the fight (`Game::phased_units`): nothing targets it, it
/// doesn't fight and its death can't count, until a step shows it again.
/// A conversation keeps its cast as it is until it closes.
fn cutscene_cast_names(talk: &viewer::Talk) -> HashSet<String> {
    let mut cast = HashSet::new();
    if let Some(npc) = talk.npc.as_deref() {
        let lower = npc.trim().to_ascii_lowercase();
        if !lower.is_empty() {
            cast.insert(lower);
        }
    }
    for fqn in talk.speaker_fqns.values() {
        let lower = fqn.trim().to_ascii_lowercase();
        if !lower.is_empty() {
            cast.insert(lower);
        }
    }
    cast
}

fn dyn_piece_visible(
    piece_name: &str,
    entry: &openhero_state::phases::PhasedPlaceableEntry,
    dyn_state: Option<&str>,
    overlay: &swtor_world::phases::PhaseOverlay,
) -> bool {
    if let Some(&forced) = overlay
        .hydra_dyn_piece
        .get(&(entry.record.clone(), piece_name.to_string()))
    {
        return forced;
    }
    // A script names a rig by its row. Hiding it hides every pose, and showing
    // it shows the pose of the state it is in.
    let row = swtor_world::placeables::rigs::row_name(piece_name);
    if row != piece_name
        && overlay
            .hydra_dyn_piece
            .get(&(entry.record.clone(), row.to_string()))
            == Some(&false)
    {
        return false;
    }
    let Some(state) = dyn_state else {
        return true;
    };
    let lower_piece = piece_name.to_ascii_lowercase();
    if let Some(piece) = entry.meta.piece_states.iter().find(|p| {
        p.visual
            .as_deref()
            .is_some_and(|v| v.to_ascii_lowercase() == lower_piece)
    }) {
        return piece.shows_in_state(state);
    }
    true
}

/// The parts of every rig whose record a scene has in its cast.
fn rigs_drawn_by_scene(
    placeables: &openhero_state::phases::PhasedPlaceables,
    in_cast: impl Fn(&str) -> bool,
) -> Vec<Entity> {
    placeables
        .entries
        .iter()
        .filter(|entry| in_cast(&entry.record))
        .flat_map(|entry| &entry.child_pieces)
        .filter(|(piece, _)| {
            swtor_world::placeables::rigs::row_name(piece.as_str()) != piece.as_str()
        })
        .flat_map(|(_, parts)| parts.iter().copied())
        .collect()
}

/// The [`swtor_world::phases::copy_key`]s of the characters out of sight while
/// another placed copy of their record is in sight. Neither their name nor
/// their record tells their bodies apart. `drawn_for_another` holds the names
/// whose body also stands for someone in sight.
fn hidden_copies(npcs: &[viewer::Npc], drawn_for_another: &HashSet<String>) -> HashSet<String> {
    let in_sight: HashSet<&str> = npcs
        .iter()
        .filter(|n| !n.phased_out)
        .map(|n| n.record.as_str())
        .collect();
    npcs.iter()
        .filter(|n| n.phased_out && in_sight.contains(n.record.as_str()))
        .filter(|n| !drawn_for_another.contains(&n.name))
        .map(|n| swtor_world::phases::copy_key(&n.record, n.position))
        .collect()
}

/// What the log last said about phasing.
#[derive(Default)]
pub(crate) struct PhasingReport {
    hidden: Vec<String>,
    parked: usize,
}

impl PhasingReport {
    /// The line for the log, when it would say something new. Phasing is worked
    /// out again for every foe that comes in, mostly with the same result.
    fn line(&mut self, hidden: &HashSet<String>, parked: usize) -> Option<String> {
        let mut names: Vec<String> = hidden.iter().cloned().collect();
        names.sort_unstable();
        if names == self.hidden && parked == self.parked {
            return None;
        }
        self.hidden = names;
        self.parked = parked;
        if self.hidden.is_empty() && parked == 0 {
            return None;
        }
        let some = &self.hidden[..self.hidden.len().min(6)];
        Some(format!(
            "phasing: {} hidden, {parked} foes parked by the player's missions ({}, …)",
            self.hidden.len(),
            some.join(", ")
        ))
    }
}

/// Who comes and goes together: the members of one placed encounter, or else
/// the one NPC that a spawner put at its place.
fn group_of(npc: &viewer::Npc) -> (String, Option<u64>, Option<[i32; 3]>) {
    let alone = npc.encounter.is_none().then_some(npc.position);
    (npc.record.clone(), npc.encounter, alone)
}

/// A mission step that changes while a conversation is open takes nobody away
/// whom the conversation uses (`in_talk`): they and their group stay until it
/// closes. Another copy of such a person, which the new step brings in, waits
/// until then as well. `was_out` has who was out of sight before, in the order
/// of `npcs`. Returns whether anybody stayed.
fn keep_cast_in_place(
    npcs: &mut [viewer::Npc],
    was_out: &[bool],
    mut in_talk: impl FnMut(&viewer::Npc) -> bool,
) -> bool {
    let mut changing = |leaving: bool| -> HashSet<_> {
        npcs.iter()
            .zip(was_out)
            .filter(|(npc, was_out)| npc.phased_out == leaving && **was_out != leaving)
            .filter(|(npc, _)| in_talk(npc))
            .map(|(npc, _)| group_of(npc))
            .collect()
    };
    let mut held = changing(true);
    if held.is_empty() {
        return false;
    }
    held.extend(changing(false));
    for (npc, was_out) in npcs.iter_mut().zip(was_out) {
        if held.contains(&group_of(npc)) {
            npc.phased_out = *was_out;
        }
    }
    true
}

/// Whether the open conversation `talk` uses `npc`. `plays` tells which
/// `npc.…` records the NPC's own body stands for.
fn is_in_talk(
    talk: &viewer::Talk,
    npc: &viewer::Npc,
    plays: impl FnOnce(&viewer::Npc) -> Vec<String>,
) -> bool {
    if talk
        .npc
        .as_deref()
        .is_some_and(|name| name.eq_ignore_ascii_case(&npc.name))
        || npc
            .conversation
            .as_deref()
            .is_some_and(|c| c.eq_ignore_ascii_case(&talk.name))
    {
        return true;
    }
    let cast = &talk.walk.conversation.cast;
    plays(npc).iter().any(|record| {
        cast.iter()
            .map(|(_, member)| member)
            .chain(talk.speaker_fqns.values())
            .any(|member| member.eq_ignore_ascii_case(record))
    })
}

/// Unified phasing and visibility sync across NPCs, foes, and tracked
/// placeables (`PhasedPlaceables`) using [`swtor_story::phases::resolve_visibility`].
/// Re-evaluates when the quest log, the companions, the player's level, the
/// NPC/foe/alias counts, `PhaseState::dirty_epoch` or who stays in sight to
/// give a mission back ([`crate::map_givers`]) change. The effects on
/// the player count too if a condition here looked at them the last time.
#[allow(clippy::too_many_arguments)]
pub(crate) fn sync_phase_visibility(
    mut game: ResMut<Game>,
    mut index: ResMut<QuestIndex>,
    mut phase_state: Option<ResMut<openhero_state::phases::PhaseState>>,
    mut phased_placeables: Option<ResMut<openhero_state::phases::PhasedPlaceables>>,
    mut walk: Option<ResMut<viewer::Walk>>,
    (shared_install, shared_catalog, switches): (
        Option<Res<viewer::SharedInstall>>,
        Option<Res<viewer::SharedCatalog>>,
        Option<Res<viewer_area::area_stream::AreaSwitches>>,
    ),
    mut bodies: Query<
        (
            Entity,
            Option<&viewer_bodies::SkinnedBody>,
            Option<&viewer_bodies::Body>,
            Option<&viewer_bodies::NpcSpawner>,
            Option<&viewer_area::area_stream::move_points::NpcPlace>,
            Option<&viewer_bodies::NpcPlacement>,
            Has<viewer_area::area_stream::HiddenAtSpawn>,
            &mut Visibility,
        ),
        Or<(With<viewer_bodies::SkinnedBody>, With<viewer_bodies::Body>)>,
    >,
    mut piece_vis: Query<
        &mut Visibility,
        (
            Without<viewer_bodies::SkinnedBody>,
            Without<viewer_bodies::Body>,
        ),
    >,
    aliases: Option<Res<viewer_bodies::SpeakerAliases>>,
    cutscene: Option<Res<viewer::state::CutsceneState>>,
    givers: Option<Res<crate::map_givers::MissionGivers>>,
    mut last: Local<Option<(sim::quests::Log, usize, usize, usize, u64, u64)>>,
    mut scratch: Local<(
        HashSet<String>,
        HashSet<play::EntityId>,
        HashSet<Entity>,
        HashMap<String, Option<u64>>,
        Option<(Option<String>, usize, HashSet<String>)>,
        bool,
        HashSet<String>,
        Option<(u64, u64)>,
        bool,
        HashSet<String>,
        bool,
        PhasingReport,
    )>,
    mut commands: Commands,
) {
    let (
        hidden,
        parked_set,
        ours,
        cnd_id_cache,
        last_cast,
        was_talking,
        twins,
        level_and_effects,
        effects_matter,
        lone_copies,
        look_after_scene,
        reported,
    ) = &mut *scratch;
    let Some(missions) = index.loaded() else {
        return;
    };
    let g = &mut *game;
    let aliased = aliases.as_ref().map_or(0, |a| a.0.len());
    let dirty_epoch = phase_state.as_deref().map_or(0, |p| p.0.dirty_epoch);
    let mut comp_fp: u64 = 0xcbf2_9ce4_8422_2325;
    for c in g.world.companions().iter() {
        if c.unlocked {
            comp_fp ^= c.spec_id;
            comp_fp = comp_fp.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
    // The area's placeables are tracked once it has loaded them.
    let tracked = phased_placeables.as_deref().map_or(0, |p| p.entries.len());
    comp_fp = (comp_fp ^ tracked as u64).wrapping_mul(0x0000_0100_0000_01b3);
    // Effects come and go all the time in a fight, so they are looked at twice
    // a second. A change asks every condition again.
    const LOOK_AT_EFFECTS_MS: u64 = 500;
    let sim_now = g.world.now;
    let looked = match *level_and_effects {
        Some((at, seen)) if sim_now >= at && sim_now - at < LOOK_AT_EFFECTS_MS => seen,
        _ => {
            let seen = viewer_area::area_stream::level_and_effects_fingerprint(g, *effects_matter);
            *level_and_effects = Some((sim_now, seen));
            seen
        }
    };
    comp_fp = (comp_fp ^ looked).wrapping_mul(0x0000_0100_0000_01b3);
    let stays_changed = givers.as_deref().map_or(0, |m| m.stays_changed());
    comp_fp = (comp_fp ^ stays_changed).wrapping_mul(0x0000_0100_0000_01b3);
    let same = last.as_ref().is_some_and(|(log, n, f, a, epoch, cfp)| {
        *log == g.world.quests
            && *n == g.npcs.len()
            && *f == g.foe_spawners.len()
            && *a == aliased
            && *epoch == dirty_epoch
            && *cfp == comp_fp
    });
    // The rigs a scene took over come back in the state they are in by then,
    // and the people it kept in place go where the missions have them.
    let same = same && !(g.talk.is_none() && std::mem::take(look_after_scene));
    if same && g.talk.is_none() && !*was_talking {
        return;
    }
    if !same {
        let started = std::time::Instant::now();
        let why = last.as_ref().map(|(log, npcs, foes, others, epoch, rest)| {
            [
                (*log != g.world.quests, "the quest log"),
                (*npcs != g.npcs.len(), "the number of NPCs"),
                (*foes != g.foe_spawners.len(), "the number of foes"),
                (*others != aliased, "the NPCs drawn as another"),
                (*epoch != dirty_epoch, "a script or an object"),
                (
                    *rest != comp_fp,
                    "the companions, the objects, the level, the effects or a mission giver",
                ),
            ]
        });
        // Only the conditions tested below are to count.
        viewer_area::area_stream::take_asked_about_effects();
        // Clear Hydra overrides only for records explicitly named on any newly
        // entered quest step.
        if let (Some((prev_log, ..)), Some(ps)) = (last.as_ref(), phase_state.as_deref_mut()) {
            for mission in missions.iter() {
                let prev_step = match prev_log.progress(mission.id) {
                    Some(sim::quests::Progress::At(s)) => Some(s),
                    _ => None,
                };
                let curr_step = match g.world.quests.progress(mission.id) {
                    Some(sim::quests::Progress::At(s)) => Some(s),
                    _ => None,
                };
                if curr_step != prev_step
                    && let Some(step) = curr_step
                {
                    let named = missions.records_named_on_step(mission.id, step);
                    if !named.is_empty() {
                        ps.clear_hydra_for_records(named);
                    }
                }
            }
        }

        let log = g.world.quests.clone();
        let rules = viewer_area::area_stream::cached_phase_rules();
        let install_ref = shared_install.as_deref().map(|i| &*i.0);
        let catalog_ref = shared_catalog.as_deref().map(|c| &*c.0);
        let default_overlay = swtor_world::phases::PhaseOverlay::default();
        let overlay = phase_state.as_deref().map_or(&default_overlay, |ps| &ps.0);
        let area_id = overlay.area_id.as_str();
        let pctx = viewer_area::area_stream::build_player_phase_context(
            g,
            area_id,
            Some(missions),
            install_ref,
            catalog_ref,
            phase_state.as_deref(),
        );
        let quest_step_refs = pctx.quest_step_refs();
        let now_ms = g.world.now;

        // Nobody new has come in, so who was out of sight is known.
        let known = last
            .as_ref()
            .is_some_and(|(_, npcs, ..)| *npcs == g.npcs.len());
        let was_out: Vec<bool> = g.npcs.iter().map(|n| n.phased_out).collect();
        for npc in &mut g.npcs {
            let is_companion = npc.record.contains(".companion.") || npc.name.contains("companion");
            let client_condition_result = install_ref.zip(catalog_ref).and_then(|(inst, cat)| {
                viewer_area::area_stream::eval_spawner_client_visibility(
                    inst,
                    cat,
                    &npc.record,
                    &pctx.cond_ctx,
                    cnd_id_cache,
                )
            });
            let input = swtor_world::phases::VisibilityInput {
                area_id,
                record: &npc.record,
                is_companion_spawner: is_companion,
                is_event_content: swtor_world::spawners::is_event_content(&npc.record),
                client_condition_result,
                player_class: pctx.player_class.as_deref(),
                unlocked_contacts: &pctx.unlocked_contacts,
                quest_steps: &quest_step_refs,
                missions_phase: if givers.as_deref().is_some_and(|m| m.stays(&npc.record)) {
                    Some(true)
                } else {
                    missions.phase(&npc.record, &log)
                },
                default_visible: true,
                place: Some(npc.position),
                now_ms,
                ..Default::default()
            };
            npc.phased_out =
                !swtor_world::phases::resolve_visibility(&input, overlay, rules).visible;
        }
        if known && let Some(talk) = g.talk.as_ref() {
            let plays = |npc: &viewer::Npc| -> Vec<String> {
                let Some((install, catalog)) = install_ref.zip(catalog_ref) else {
                    return vec![];
                };
                bodies
                    .iter()
                    .filter_map(|(_, _, _, _, place, placement, _, _)| place.zip(placement))
                    .find(|(place, placement)| {
                        place.0 == npc.position && placement.0.fqn == npc.record
                    })
                    .and_then(|(_, placement)| catalog.spawned_records(install, &placement.0).ok())
                    .map(|records| records.into_iter().map(|(name, _)| name).collect())
                    .unwrap_or_default()
            };
            if keep_cast_in_place(&mut g.npcs, &was_out, |npc| is_in_talk(talk, npc, plays)) {
                *look_after_scene = true;
            }
        }
        static PHASE_LOG_FILTER: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
        if let Some(wanted) = PHASE_LOG_FILTER
            .get_or_init(|| std::env::var("OPENHERO_PHASE_LOG").ok())
            .as_deref()
        {
            for npc in g.npcs.iter().filter(|n| n.record.contains(wanted)) {
                info!(
                    "phase: {} {}",
                    npc.record,
                    if npc.phased_out { "hidden" } else { "shown" }
                );
            }
        }

        let body = |name: &str| -> String {
            aliases
                .as_ref()
                .and_then(|a| a.0.get(name))
                .cloned()
                .unwrap_or_else(|| name.to_string())
        };
        let shown: HashSet<String> = g
            .npcs
            .iter()
            .filter(|n| !n.phased_out)
            .map(|n| body(&n.name))
            .collect();
        *hidden = g
            .npcs
            .iter()
            .filter(|n| n.phased_out)
            .map(|n| body(&n.name))
            .filter(|b| !shown.contains(b))
            .collect();
        // Someone hidden who shares a name with someone shown is told by the
        // record of their own body, unless that body is the one drawn for
        // both.
        let drawn_for_another: HashSet<String> = g
            .npcs
            .iter()
            .filter(|n| !n.phased_out)
            .filter(|n| body(&n.name) != n.name)
            .map(|n| body(&n.name))
            .collect();
        *twins = swtor_world::cutscene::AreaCast::new(
            g.npcs
                .iter()
                .filter(|n| !drawn_for_another.contains(&n.name))
                .map(|n| (n.name.as_str(), n.record.as_str(), n.phased_out, false)),
        )
        .twins;

        *lone_copies = hidden_copies(&g.npcs, &drawn_for_another);

        let mut foe_out = |id: &play::EntityId| {
            g.foe_spawners.get(id).is_some_and(|(spawner, encounter)| {
                let missions_phase = match (
                    missions.phase(spawner, &log),
                    encounter.as_deref().and_then(|e| missions.phase(e, &log)),
                ) {
                    (Some(false), _) | (_, Some(false)) => Some(false),
                    (Some(true), _) | (_, Some(true)) => Some(true),
                    _ => None,
                };
                let is_event = swtor_world::spawners::is_event_content(spawner)
                    || encounter
                        .as_deref()
                        .is_some_and(swtor_world::spawners::is_event_content);
                let client_condition_result =
                    install_ref.zip(catalog_ref).and_then(|(inst, cat)| {
                        viewer_area::area_stream::eval_spawner_client_visibility(
                            inst,
                            cat,
                            spawner,
                            &pctx.cond_ctx,
                            cnd_id_cache,
                        )
                    });
                let input = swtor_world::phases::VisibilityInput {
                    area_id,
                    record: spawner,
                    is_companion_spawner: spawner.contains(".companion."),
                    is_event_content: is_event,
                    client_condition_result,
                    player_class: pctx.player_class.as_deref(),
                    unlocked_contacts: &pctx.unlocked_contacts,
                    quest_steps: &quest_step_refs,
                    missions_phase,
                    default_visible: true,
                    now_ms,
                    place: viewer_area::hydra_runner::owners::place_of_unit(*id),
                    ..Default::default()
                };
                !swtor_world::phases::resolve_visibility(&input, overlay, rules).visible
            })
        };

        let (park, keep): (Vec<sim::Unit>, Vec<sim::Unit>) = std::mem::take(&mut g.world.units)
            .into_iter()
            .partition(|u| u.id != crate::PLAYER && foe_out(&u.id));
        let (stay, mut back): (Vec<sim::Unit>, Vec<sim::Unit>) =
            std::mem::take(&mut g.phased_units)
                .into_iter()
                .partition(|u| foe_out(&u.id));
        let player_at = g.world.unit(crate::PLAYER).map(|u| u.position);
        for u in &mut back {
            let near = player_at.is_some_and(|p| {
                let d = [0, 1, 2].map(|i| i64::from(u.position[i] - p[i]));
                d.iter().map(|x| x * x).sum::<i64>() <= ENGAGE_ON_SHOW_CM.pow(2)
            });
            let target = g
                .foe_spawners
                .get(&u.id)
                .is_some_and(|(spawner, encounter)| {
                    missions.current_kill_target(&log, spawner)
                        || encounter
                            .as_deref()
                            .is_some_and(|e| missions.current_kill_target(&log, e))
                });
            if near
                && target
                && let Some(brain) = u.brain.as_mut()
            {
                brain.add_threat(crate::PLAYER, 1);
            }
        }
        g.world.units = keep;
        g.world.units.extend(back);
        g.phased_units = stay;
        g.phased_units.extend(park);
        *parked_set = g.phased_units.iter().map(|u| u.id).collect();
        if let Some(w) = walk.as_deref_mut() {
            for (id, foe) in &mut w.foes {
                foe.active = !parked_set.contains(id);
            }
        }
        for u in &mut g.world.units {
            if u.target.is_some_and(|t| parked_set.contains(&t)) {
                u.target = None;
            }
        }
        if g.soft.current.is_some_and(|t| parked_set.contains(&t)) {
            g.soft.current = None;
            g.soft.locked = false;
        }

        // Sync PhasedPlaceables (PNP-5 / PNP-7): visibility, dyn.* child pieces,
        // usability, collision instances, and PlaceableMarker visibility.
        if let Some(pp) = phased_placeables.as_deref()
            && !pp.entries.is_empty()
        {
            let interactable_idx: HashMap<u64, usize> = g
                .interactables
                .iter()
                .enumerate()
                .map(|(idx, item)| (item.id, idx))
                .collect();
            let mut states_now: HashMap<usize, String> = HashMap::new();
            for (entry_idx, entry) in pp.entries.iter().enumerate() {
                let spawners = pp.spawners_of(entry_idx);
                let own_state = swtor_world::placeables::rules::object_state(
                    &overlay.placeable_states,
                    &entry.record,
                    entry.interactable_id,
                );
                // A state the record does not list ends the use of an object
                // the player used. One a script gave the whole record does not,
                // as a mission may still need the object.
                let used = entry.interactable_id.is_some_and(|id| {
                    overlay.placeable_states.contains_key(
                        &swtor_world::placeables::rules::object_key(&entry.record, id),
                    )
                });
                let dyn_usable = own_state
                    .or(entry.meta.start_state.as_ref())
                    .filter(|state| used || entry.meta.lists_state(state))
                    .and_then(|state| entry.meta.usable_in(state));
                let client_condition_result =
                    install_ref.zip(catalog_ref).and_then(|(inst, cat)| {
                        viewer_area::area_stream::object_client_visibility(
                            inst,
                            cat,
                            spawners,
                            &pctx.cond_ctx,
                            cnd_id_cache,
                        )
                    });
                let input = swtor_world::phases::VisibilityInput {
                    area_id,
                    record: &entry.record,
                    is_event_content: swtor_world::spawners::is_event_content(&entry.record),
                    client_condition_result,
                    player_class: pctx.player_class.as_deref(),
                    unlocked_contacts: &pctx.unlocked_contacts,
                    quest_steps: &quest_step_refs,
                    missions_phase: swtor_world::phases::placeable_phase(
                        missions.phase(&entry.record, &log),
                        spawners,
                        |name| missions.phase(name, &log),
                    ),
                    mission_dyn_state: viewer_area::area_stream::mission_state_of(
                        missions,
                        &entry.record,
                        spawners,
                        &log,
                    ),
                    default_visible: true,
                    interactable_id: entry.interactable_id,
                    now_ms,
                    always_visible: entry.meta.always_visible,
                    default_dyn_state: entry.meta.start_state.as_deref(),
                    dyn_usable,
                    blocks_collision: entry.blocks_walking,
                    ..Default::default()
                };
                let decision = swtor_world::phases::resolve_visibility(&input, overlay, rules);
                if let Some(state) = &decision.dyn_state {
                    states_now.insert(entry_idx, state.clone());
                }
                // A door standing open lets the player through.
                let mut open = false;
                let mut usable = decision.usable
                    && entry.door_lock == openhero_state::phases::DoorLock::Unlocked;
                if let Some(id) = entry.interactable_id
                    && let Some(&idx) = interactable_idx.get(&id)
                {
                    let item = &mut g.interactables[idx];
                    usable &= !g.destroyed_objects.contains(&id)
                        && crate::combat_input::mission_lock(
                            missions,
                            &log,
                            item,
                            switches.as_deref(),
                        ) != Some(true);
                    let explicit_state = own_state.is_some() || input.mission_dyn_state.is_some();
                    if explicit_state
                        && item.kind == play::interact::InteractableKind::Door
                        && let Some(closed) = decision
                            .dyn_state
                            .as_deref()
                            .and_then(|st| entry.meta.closed_in(&item.record, st))
                    {
                        item.closed = closed;
                    }
                    item.phased_out = !decision.visible;
                    item.restricted = !usable;
                    open = item.kind == play::interact::InteractableKind::Door && !item.closed;
                }
                // Route searches share the collision, and changing it while one
                // runs copies the whole area's. So it is only touched when
                // something in it changes.
                let solid = decision.blocks_collision && !open;
                for &col_idx in &entry.collision_instances {
                    let changes = walk
                        .as_deref()
                        .and_then(|w| w.collision.instance_active(col_idx))
                        .is_some_and(|now| now != solid);
                    if changes && let Some(w) = walk.as_deref_mut() {
                        std::sync::Arc::make_mut(&mut w.collision)
                            .set_instance_active(col_idx, solid);
                    }
                }
                for (piece_name, entities) in &entry.child_pieces {
                    let show_piece = decision.visible
                        && dyn_piece_visible(
                            piece_name,
                            entry,
                            decision.dyn_state.as_deref(),
                            overlay,
                        );
                    let target_vis = if show_piece {
                        Visibility::Inherited
                    } else {
                        Visibility::Hidden
                    };
                    for &ent in entities {
                        if let Ok(mut v) = piece_vis.get_mut(ent)
                            && *v != target_vis
                        {
                            *v = target_vis;
                        }
                    }
                }
                if let Some(marker_ent) = entry.marker_entity
                    && let Ok(mut v) = piece_vis.get_mut(marker_ent)
                {
                    let show_marker = decision.visible && usable;
                    v.set_if_neq(if show_marker {
                        Visibility::Inherited
                    } else {
                        Visibility::Hidden
                    });
                }
            }
            if pp.states_now != states_now
                && let Some(pp) = phased_placeables.as_deref_mut()
            {
                pp.states_now = states_now;
            }
        }

        if let Some(line) = reported.line(hidden, parked_set.len()) {
            info!("{line}");
        }
        debug!(
            "phasing: worked out again in {:.2} ms because of {}",
            started.elapsed().as_secs_f64() * 1000.0,
            why.map_or_else(
                || "the first look at the area".to_string(),
                |why| {
                    let changed: Vec<&str> = why
                        .iter()
                        .filter(|(new, _)| *new)
                        .map(|(_, name)| *name)
                        .collect();
                    if changed.is_empty() {
                        "a scene that ended".to_string()
                    } else {
                        changed.join(", ")
                    }
                }
            )
        );
        let updated_epoch = phase_state
            .as_deref()
            .map_or(dirty_epoch, |p| p.0.dirty_epoch);
        *effects_matter = viewer_area::area_stream::take_asked_about_effects();
        *last = Some((
            log,
            g.npcs.len(),
            g.foe_spawners.len(),
            aliased,
            updated_epoch,
            comp_fp,
        ));
    }

    // A scene draws the rigs in its cast itself and plays their clips, so the
    // ones that stand in the area are out of sight until it closes.
    if let Some(staged) = g.talk.as_ref().and_then(|talk| talk.director.as_ref())
        && !staged.prop_anchors.is_empty()
        && let Some(pp) = phased_placeables.as_deref()
    {
        for ent in rigs_drawn_by_scene(pp, |record| staged.prop_anchors.contains_key(record)) {
            *look_after_scene = true;
            if let Ok(mut v) = piece_vis.get_mut(ent)
                && *v != Visibility::Hidden
            {
                *v = Visibility::Hidden;
            }
        }
    }

    // Narrow cutscene freeze: only freeze entities belonging to the active
    // conversation cast (`Talk::npc` and `Talk::speaker_fqns`).
    // A scene gives its actors back a little after the talk has closed, in the
    // sight they had before it, so they are looked at once more then.
    *was_talking = g.talk.is_some() || cutscene.as_ref().is_some_and(|c| !c.saved_npcs.is_empty());
    let cast = g.talk.as_ref().map(|talk| {
        let speaker_len = talk.speaker_fqns.len();
        let reuse = last_cast
            .as_ref()
            .is_some_and(|(npc, len, _)| *npc == talk.npc && *len == speaker_len);
        if !reuse {
            let set = cutscene_cast_names(talk);
            *last_cast = Some((talk.npc.clone(), speaker_len, set));
        }
        &last_cast.as_ref().expect("just populated").2
    });
    for (entity, skinned, unit, home, place, _, hidden_at_spawn, mut shown) in &mut bodies {
        // One of several placed copies is told by its record and its place.
        let copy = !lone_copies.is_empty()
            && home.zip(place).is_some_and(|(home, place)| {
                lone_copies.contains(&swtor_world::phases::copy_key(&home.0, place.0))
            });
        let twin = copy || home.is_some_and(|home| twins.contains(&home.0));
        // A scene decides itself whether the bodies it has placed are seen.
        // The inquisitor's opening uses the area's own apprentices, which the
        // mission otherwise hides.
        if cast.is_some()
            && cutscene
                .as_ref()
                .is_some_and(|c| c.saved_npcs.contains_key(&entity))
        {
            continue;
        }
        if let Some(cast_set) = cast
            && let Some(spawner) = skinned.and_then(|s| s.spawner.as_deref())
            && cast_set.contains(&spawner.to_ascii_lowercase())
            && !twin
        {
            continue;
        }
        let named = skinned
            .and_then(|s| s.spawner.as_deref())
            .is_some_and(|name| hidden.contains(name));
        let foe = unit.is_some_and(|b| parked_set.contains(&b.0));
        if named || twin || foe {
            if *shown != Visibility::Hidden {
                *shown = Visibility::Hidden;
            }
            ours.insert(entity);
        } else if ours.remove(&entity) || hidden_at_spawn {
            *shown = Visibility::Inherited;
        }
        if hidden_at_spawn {
            commands
                .entity(entity)
                .try_remove::<viewer_area::area_stream::HiddenAtSpawn>();
        }
    }
}

/// Arrival tasks, which the game's server finishes from its own triggers:
/// a taxi ride landing where a task's event says ("Take a Speeder to the
/// Gnarls": `hook_take_a_transport_to_the_gnarls`, done at the Gnarls
/// Outpost terminal), and entering the interior a task points to ("Secure
/// the Gnarls Cavern": the cave's map page). The overworld page is not a
/// place to arrive at: a task pointing there waits for its event. Looked at
/// again whenever the page or the log changes, so a step that starts with
/// the player already inside is done too.
#[cfg(feature = "flash_hud")]
pub(crate) fn arrive_on_pages(
    mut game: ResMut<Game>,
    mut index: ResMut<QuestIndex>,
    overlay: Option<Res<crate::flash::Overlay>>,
    mut last: Local<Option<(u64, sim::quests::Log)>>,
) {
    if let Some(missions) = index.loaded()
        && let Some(terminal) = crate::taxi::take_arrival()
    {
        let g = &mut *game;
        let changes = missions.record_transport(&mut g.world.quests, &terminal);
        if !changes.is_empty() {
            info!("missions: a taxi landed at {terminal}");
            crate::combat_input::report_mission_changes(g, missions, changes);
            crate::story::save_quests(g);
        }
    }
    let Some((page, interior)) = overlay.and_then(|o| o.map_page_id()) else {
        return;
    };
    if game.talk.is_some()
        || last
            .as_ref()
            .is_some_and(|(p, log)| *p == page && *log == game.world.quests)
    {
        return;
    }
    let Some(missions) = index.loaded() else {
        return;
    };
    let g = &mut *game;
    if interior {
        let changes = missions.record_arrival(&mut g.world.quests, page);
        if !changes.is_empty() {
            info!("missions: arrived on map page {page:016x}");
            crate::combat_input::report_mission_changes(g, missions, changes);
            crate::story::save_quests(g);
        }
    }
    *last = Some((page, g.world.quests.clone()));
}

/// Keeps each marker over its NPC's head, facing the camera.
pub(crate) fn face_mission_markers(
    game: Res<Game>,
    cameras: Query<&GlobalTransform, With<viewer::MainCamera>>,
    places: Query<&GlobalTransform, Without<MarkerQuad>>,
    mut quads: Query<(&MarkerQuad, &mut Transform, &mut Visibility)>,
) {
    let Ok(eye) = cameras.single() else {
        return;
    };
    let hidden = game.hud_out_of_sight();
    for (quad, mut at, mut shown) in &mut quads {
        let centre = match quad.over {
            Over::Object(place) => Some(place),
            Over::Body(body) => places.get(body).ok().map(|body| {
                let (scale, _, feet) = body.to_scale_rotation_translation();
                let up = viewer_bodies::fx::NAMEPLATE_HEIGHT + viewer_bodies::fx::ABOVE_NAMEPLATE;
                feet + Vec3::Y * up * scale.y
            }),
        };
        let Some(centre) = centre.filter(|_| !hidden) else {
            shown.set_if_neq(Visibility::Hidden);
            continue;
        };
        // Square on to the camera, tilting with it, as SWTOR's billboard
        // particle (`OrientationAxis=XYZ`) does.
        at.set_if_neq(
            Transform::from_translation(centre)
                .looking_at(centre - (eye.translation() - centre), Vec3::Y),
        );
        shown.set_if_neq(Visibility::Inherited);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Of three captives of one record, the freed one goes out of sight. The
    /// others keep their bodies.
    #[test]
    fn only_the_freed_copy_loses_its_body() {
        let captive = |x: i32, phased_out| viewer::Npc {
            name: "captive".into(),
            record: "spn.test.captive".into(),
            position: [x, 0, 0],
            conversation: None,
            screen_name: None,
            phased_out,
            vendor_packages: vec![],
            vendor_repair: false,
            encounter: None,
            stands: None,
        };
        let key = |x| swtor_world::phases::copy_key("spn.test.captive", [x, 0, 0]);
        let none = HashSet::new();
        let npcs = [captive(0, false), captive(500, true), captive(900, false)];
        assert_eq!(hidden_copies(&npcs, &none), HashSet::from([key(500)]));
        // With all of them out of sight, their name alone hides them.
        let npcs = [captive(0, true), captive(500, true)];
        assert!(hidden_copies(&npcs, &none).is_empty());
    }

    /// The Esseles: using the console ends the step that shows Chief Engineer
    /// Salen and his people, just as the talk with him opens. A later step
    /// brings in a second copy of them.
    #[test]
    fn a_step_that_changes_in_a_talk_leaves_its_people_in_place() {
        let person = |record: &str, encounter, x: i32, phased_out| viewer::Npc {
            name: record.rsplit('.').next().unwrap().into(),
            record: record.into(),
            position: [x, 0, 0],
            conversation: None,
            screen_name: None,
            phased_out,
            vendor_packages: vec![],
            vendor_repair: false,
            encounter,
            stands: None,
        };
        // The step has hidden the first group and the passer-by, and shows the
        // second group.
        let mut npcs = [
            person("enc.test.salen_first", Some(1), 0, true),
            person("enc.test.salen_first", Some(1), 100, true),
            person("spn.test.passer_by", None, 200, true),
            person("enc.test.salen_second", Some(2), 300, false),
            person("spn.test.newcomer", None, 400, false),
        ];
        let was_out = [false, false, false, true, true];
        let salen = |n: &viewer::Npc| [0, 300].contains(&n.position[0]);
        assert!(keep_cast_in_place(&mut npcs, &was_out, salen));
        let out = |npcs: &[viewer::Npc]| npcs.iter().map(|n| n.phased_out).collect::<Vec<_>>();
        assert_eq!(out(&npcs), [false, false, true, true, false]);

        // Somebody the talk uses may still come in when nobody had to stay.
        let mut npcs = [person("spn.test.newcomer", None, 300, false)];
        assert!(!keep_cast_in_place(&mut npcs, &[true], salen));
        assert_eq!(out(&npcs), [false]);
    }

    fn mission(id: u64, class: bool) -> Mission {
        Mission {
            id,
            class_quest: class,
            marker: if class {
                MarkerKind::Story
            } else {
                MarkerKind::Standard
            },
            ..Default::default()
        }
    }

    fn talk(mission: usize, step: i64) -> Objective {
        Objective {
            mission,
            step,
            key: 7,
            count: 1,
        }
    }

    #[test]
    fn the_npc_a_held_step_sends_you_to_carries_the_marker() {
        let missions = [mission(10, true), mission(20, false)];
        let at = |i: usize| missions.get(i);
        let mut log = sim::quests::Log::default();
        log.take(10);
        log.set_step(10, 2);
        // Its mission is at another step, or not held: no marker.
        assert_eq!(marker_for(&[talk(0, 3)], &[], at, &log), None);
        assert_eq!(marker_for(&[talk(1, 2)], &[], at, &log), None);
        assert_eq!(
            marker_for(&[talk(0, 2)], &[], at, &log),
            Some(Marker::Talk(MarkerKind::Story))
        );
        // Spoken to: the task is done and the marker goes.
        log.add_task(10, 7, 1);
        assert_eq!(marker_for(&[talk(0, 2)], &[], at, &log), None);
    }

    #[test]
    fn a_class_mission_marker_wins_and_hidden_missions_show_none() {
        let mut hidden = mission(30, false);
        hidden.hidden = true;
        let missions = [mission(10, true), mission(20, false), hidden];
        let at = |i: usize| missions.get(i);
        let mut log = sim::quests::Log::default();
        for id in [10, 20, 30] {
            log.take(id);
            log.set_step(id, 1);
        }
        assert_eq!(
            marker_for(&[talk(1, 1), talk(0, 1)], &[], at, &log),
            Some(Marker::Talk(MarkerKind::Story))
        );
        assert_eq!(
            marker_for(&[talk(1, 1)], &[], at, &log),
            Some(Marker::Talk(MarkerKind::Standard))
        );
        assert_eq!(marker_for(&[talk(2, 1)], &[], at, &log), None);
    }

    #[test]
    fn a_giver_carries_the_marker_of_what_they_offer() {
        let side = mission(20, false);
        let class = mission(10, true);
        let mut daily = mission(30, false);
        daily.marker = MarkerKind::Repeatable;
        let mut secret = mission(40, true);
        secret.hidden = true;
        let mut log = sim::quests::Log::default();
        assert_eq!(offer_marker(&[], &log, 50), None);
        assert_eq!(offer_marker(&[&secret], &log, 50), None);
        assert_eq!(
            offer_marker(&[&side], &log, 1),
            Some(Marker::Offer(MarkerKind::Standard))
        );
        assert_eq!(
            offer_marker(&[&side, &daily], &log, 1),
            Some(Marker::Offer(MarkerKind::Repeatable))
        );
        assert_eq!(
            offer_marker(&[&daily, &class, &side], &log, 1),
            Some(Marker::Offer(MarkerKind::Story))
        );
        // Taken, and the offers not worked out again yet.
        log.take(20);
        assert_eq!(offer_marker(&[&side], &log, 1), None);
    }

    #[test]
    fn a_giver_the_player_is_a_little_too_low_for_is_grey() {
        let mut high = mission(20, false);
        high.min_level = Some(10);
        let low = mission(30, false);
        let log = sim::quests::Log::default();
        assert_eq!(offer_marker(&[&high], &log, 6), None);
        assert_eq!(offer_marker(&[&high], &log, 7), Some(Marker::Later));
        assert_eq!(
            offer_marker(&[&high], &log, 10),
            Some(Marker::Offer(MarkerKind::Standard))
        );
        // One that can be taken now wins over one for later.
        assert_eq!(
            offer_marker(&[&high, &low], &log, 7),
            Some(Marker::Offer(MarkerKind::Standard))
        );
        assert_eq!(first_open(&[&high, &low], &log, 7).map(|m| m.id), Some(30));
        assert_eq!(Marker::Later.map_frame(), None);
    }

    const KINDS: [MarkerKind; 7] = [
        MarkerKind::Standard,
        MarkerKind::Story,
        MarkerKind::Repeatable,
        MarkerKind::Exploration,
        MarkerKind::Pvp,
        MarkerKind::Onboarding,
        MarkerKind::WorldArc,
    ];

    #[test]
    fn every_kind_of_mission_has_pictures_of_its_own() {
        let mut seen: Vec<Vec<Layer>> = vec![Marker::Later.layers()];
        for kind in KINDS {
            for marker in [Marker::Offer(kind), Marker::Talk(kind)] {
                let layers = marker.layers();
                assert!(!layers.is_empty());
                assert!(!seen.contains(&layers), "{marker:?}");
                seen.push(layers);
            }
        }
    }

    #[test]
    fn the_install_holds_every_picture() {
        let Some(install) =
            tor_vfs::Install::find().and_then(|root| tor_vfs::Install::open(&root).ok())
        else {
            return;
        };
        for kind in KINDS {
            for marker in [Marker::Offer(kind), Marker::Talk(kind), Marker::Later] {
                for layer in marker.layers() {
                    let bytes = install
                        .read(&layer.path())
                        .and_then(Result::ok)
                        .unwrap_or_else(|| panic!("{}", layer.path()));
                    viewer::dds::image(&bytes).unwrap();
                }
            }
        }
    }

    #[test]
    fn a_foe_a_task_has_you_defeat_carries_no_marker() {
        let missions = [mission(10, true)];
        let at = |i: usize| missions.get(i);
        let mut log = sim::quests::Log::default();
        log.take(10);
        log.set_step(10, 4);
        // "Defeat Flesh Raiders" lists the raiders both to kill and to use.
        assert_eq!(marker_for(&[talk(0, 4)], &[talk(0, 4)], at, &log), None);
        assert_eq!(
            marker_for(&[talk(0, 4)], &[], at, &log),
            Some(Marker::Talk(MarkerKind::Story))
        );
        // "Defeat Devotek" names his spawner to use, but its task has him
        // to kill (by his npc record, not the spawner the marker asks for).
        let mut duel = mission(10, true);
        duel.steps = vec![swtor_world::quests::MissionStep {
            branch: 1,
            number: 4,
            tasks: vec![swtor_world::quests::MissionTask {
                key: 7,
                count: 1,
                kills: vec![99],
                ..Default::default()
            }],
            ..Default::default()
        }];
        let duels = [duel];
        let at = |i: usize| duels.get(i);
        assert_eq!(marker_for(&[talk(0, 4)], &[], at, &log), None);
    }

    #[test]
    fn the_phasing_line_is_written_only_when_it_says_something_new() {
        let names = |names: &[&str]| -> HashSet<String> {
            names.iter().map(|name| name.to_string()).collect()
        };
        let mut report = PhasingReport::default();
        assert_eq!(report.line(&names(&[]), 0), None);
        let line = report.line(&names(&["b", "a"]), 0).unwrap();
        assert!(line.contains("2 hidden, 0 foes") && line.contains("(a, b, "));
        assert_eq!(report.line(&names(&["a", "b"]), 0), None);
        // The same number of others, or another foe out of the fight, is news.
        assert!(report.line(&names(&["a", "c"]), 0).is_some());
        assert!(report.line(&names(&["a", "c"]), 1).is_some());
        assert_eq!(report.line(&names(&[]), 0), None);
        assert!(report.line(&names(&["a", "c"]), 1).is_some());
    }

    #[test]
    fn dyn_piece_visible_merges_dyn_object_states_and_hydra_override() {
        let mut piece_states = std::collections::HashMap::new();
        piece_states.insert("closed".to_string(), true);
        piece_states.insert("open".to_string(), false);
        let entry = openhero_state::phases::PhasedPlaceableEntry {
            record: "plc.test.door".into(),
            interactable_id: Some(1),
            root_entity: Entity::PLACEHOLDER,
            child_pieces: Default::default(),
            marker_entity: None,
            meta: swtor_world::placeables::PlaceableMeta {
                piece_states: vec![swtor_world::placeables::DynPieceState {
                    visual: Some("/art/door_leaf.gr2".into()),
                    states: piece_states,
                }],
                ..Default::default()
            },
            collision_instances: Vec::new(),
            blocks_walking: true,
            door_lock: openhero_state::phases::DoorLock::Unlocked,
        };
        let mut overlay = swtor_world::phases::PhaseOverlay::default();
        assert!(dyn_piece_visible(
            "/art/door_leaf.gr2",
            &entry,
            Some("Closed"),
            &overlay
        ));
        assert!(!dyn_piece_visible(
            "/art/door_leaf.gr2",
            &entry,
            Some("Open"),
            &overlay
        ));

        // Hydra per-piece override takes precedence over dynObjectStates.
        overlay.set_hydra_dyn_piece("plc.test.door", "/art/door_leaf.gr2", true);
        assert!(dyn_piece_visible(
            "/art/door_leaf.gr2",
            &entry,
            Some("Open"),
            &overlay
        ));
    }

    #[test]
    fn a_scene_and_a_script_take_a_rig_by_its_record() {
        let rig = "/art/dynamic/spec/ship.mag";
        let hover = format!("{rig}@snaphover");
        let [part, light] = [1, 2].map(|n| Entity::from_raw_u32(n).expect("an entity"));
        let mut placeables = openhero_state::phases::PhasedPlaceables::default();
        placeables.push(openhero_state::phases::PhasedPlaceableEntry {
            record: "plc.test.ship".into(),
            interactable_id: None,
            root_entity: Entity::PLACEHOLDER,
            child_pieces: [
                (hover.clone(), vec![part]),
                ("/art/lamp.gr2".to_string(), vec![light]),
            ]
            .into_iter()
            .collect(),
            marker_entity: None,
            meta: swtor_world::placeables::PlaceableMeta {
                piece_states: vec![swtor_world::placeables::DynPieceState {
                    visual: Some(hover.clone()),
                    states: [("arrived".to_string(), true), ("gone".to_string(), false)]
                        .into_iter()
                        .collect(),
                }],
                ..Default::default()
            },
            collision_instances: Vec::new(),
            blocks_walking: true,
            door_lock: openhero_state::phases::DoorLock::Unlocked,
        });
        // Only the ship itself is the scene's to draw.
        assert_eq!(
            rigs_drawn_by_scene(&placeables, |record| record == "plc.test.ship"),
            [part]
        );
        assert!(rigs_drawn_by_scene(&placeables, |_| false).is_empty());

        let entry = &placeables.entries[0];
        let mut overlay = swtor_world::phases::PhaseOverlay::default();
        assert!(dyn_piece_visible(&hover, entry, Some("Arrived"), &overlay));
        assert!(!dyn_piece_visible(&hover, entry, Some("Gone"), &overlay));
        // A script shows a rig in the pose of its state, and hides it in all.
        overlay.set_hydra_dyn_piece("plc.test.ship", rig, true);
        assert!(!dyn_piece_visible(&hover, entry, Some("Gone"), &overlay));
        overlay.set_hydra_dyn_piece("plc.test.ship", rig, false);
        assert!(!dyn_piece_visible(&hover, entry, Some("Arrived"), &overlay));
    }
}
