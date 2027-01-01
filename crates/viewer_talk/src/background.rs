//! Lines said in the world, outside the player's own conversation.
//!
//! Two things make someone speak there. An area's script can start an
//! ambient conversation ("Play Ambient"), such as the acolytes talking
//! outside the Sith Academy. An ability's appearance script can make its
//! caster say one line of a conversation (a bark).
//!
//! Each talk goes through the same steps. A worker thread reads the
//! conversation. The lines are then matched with the characters who stand
//! near the camera. A worker thread decodes each line's voice and face, one
//! line ahead. The voice and the face start in the same frame.
//!
//! Several talks can go on at once. Nothing is done in a frame in which
//! nobody speaks and nothing was asked for.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex};

use bevy::prelude::*;
use bevy::tasks::{AsyncComputeTaskPool, Task};
use fmt_swtor::cnv::{Conversation, Node, Truth};
use play::EntityId;
use swtor_world::catalog::PrototypeCatalog;
use viewer::{Game, MainCamera, PLAYER};
use viewer_bodies::{Body, FacePlayback, NpcSpawner, SkinnedBody};
use viewer_music::sfx::ScaledAudio;
use viewer_music::vorbis::with_tables_read;

use crate::voice::{self, Voice, VoiceAudio};

/// A voice is at its full volume up to this many metres from the camera.
const FULL_VOICE_METRES: f32 = 6.0;
/// A voice is silent from this many metres on, and no talk starts there.
const VOICE_METRES: f32 = 45.0;
/// A talk ends once its speaker is this far from the camera, in metres.
const LEFT_BEHIND_METRES: f32 = 60.0;
/// A face starts to move within this many metres of the camera. Farther
/// away the lips are too small to see.
const FACE_METRES: f32 = 30.0;
/// The most talks that go on at once.
const MOST_TALKS: usize = 8;
/// How long a talk waits for its speakers to be dressed or for the player's
/// own conversation to end, in seconds.
const WAIT_SECONDS: f64 = 10.0;
/// How long until a waiting talk looks for its speakers again, in seconds.
const RETRY_SECONDS: f64 = 0.5;
/// How long a voice may go on past its face's end, in seconds, before the
/// line counts as over. Without a sound device no voice ever ends.
const OVERRUN_SECONDS: f32 = 20.0;
/// How long a line without a face may last, in seconds.
const FACELESS_SECONDS: f32 = 60.0;
/// The most nodes one talk goes through.
const MOST_NODES: usize = 256;
/// The least gain a voice's samples are scaled by. The sink's volume makes
/// up the rest, and it cannot do so from zero.
const LEAST_GAIN: f32 = 0.05;
/// The most spawners whose characters are remembered.
const MOST_SPAWNERS: usize = 4096;

/// Which of a conversation's nodes a talk starts at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Opening {
    /// The node with this ambient tag, and all that follows it.
    Tag(i64),
    /// This node alone.
    Line(i64),
    /// As [`Opening::Tag`], and a speaker who is not here is heard over the
    /// player's comlink.
    Transmission(i64),
}

/// A talk that something in the world asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpeechAsk {
    /// The conversation's record name.
    pub conversation: String,
    pub opening: Opening,
    /// The unit the script named as the speaker, when it has one.
    pub unit: Option<EntityId>,
    /// The record the script named as the speaker.
    pub target: Option<String>,
}

static ASKED: Mutex<Vec<SpeechAsk>> = Mutex::new(Vec::new());

/// Asks for a talk. It starts within the next frames if its speakers are
/// near.
pub fn ask(ask: SpeechAsk) {
    if let Ok(mut asked) = ASKED.lock() {
        asked.push(ask);
    }
}

fn take_asked() -> Vec<SpeechAsk> {
    ASKED
        .lock()
        .map(|mut asked| std::mem::take(&mut *asked))
        .unwrap_or_default()
}

/// Splits an ambient line's name (`cnv.<conversation>.<line>`) into its
/// conversation and the tag of the node it starts at. The tag is the 64-bit
/// FNV-1a hash of the line's own name in capitals.
pub fn ambient_line(name: &str) -> Option<(&str, i64)> {
    let (conversation, line) = name.trim().rsplit_once('.')?;
    (conversation.starts_with("cnv.") && !line.is_empty()).then(|| {
        (
            conversation,
            swtor_story::hydra::fnv1a_64_upper(line) as i64,
        )
    })
}

/// The name a bark goes by among an effect's sound events: its conversation
/// and its node.
pub fn bark_event(conversation: &str, node: i64) -> String {
    format!("{conversation}:{node}")
}

/// The conversation and the node of a [`bark_event`], or `None` for any
/// other sound event.
pub fn bark_of(event: &str) -> Option<(&str, i64)> {
    let (conversation, node) = event.rsplit_once(':')?;
    conversation
        .starts_with("cnv.")
        .then(|| node.parse().ok())
        .flatten()
        .map(|node| (conversation, node))
}

/// Marks the sound of a background line.
#[derive(Component)]
pub struct BackgroundVoice;

/// The talks that go on in the world.
#[derive(Resource, Default)]
pub struct BackgroundSpeech {
    waiting: Vec<Waiting>,
    talks: Vec<BackgroundTalk>,
    /// The `npc.` records each spawner record places, as far as talks have
    /// needed them.
    records: HashMap<String, Vec<String>>,
}

struct Waiting {
    ask: SpeechAsk,
    asked: f64,
    /// When to try it.
    from: f64,
}

struct BackgroundTalk {
    ask: SpeechAsk,
    asked: f64,
    stage: TalkStage,
}

enum TalkStage {
    Reading(Task<ReadTalk>),
    Speaking {
        words: Arc<Words>,
        lines: VecDeque<(i64, Entity)>,
        /// The next line, being decoded.
        coming: Option<(i64, Entity, Task<ReadLine>)>,
        current: Option<SpokenNow>,
    },
}

/// A conversation as a talk needs it.
struct Words {
    name: String,
    conversation: Conversation,
    /// Its speakers' record names, by id.
    speakers: HashMap<u64, String>,
}

struct ReadTalk {
    words: Option<Words>,
    records: Vec<(String, Vec<String>)>,
}

struct ReadLine {
    voice: Option<Vec<u8>>,
    /// The effect the voice is played with, unless it is clean.
    effect: Option<Arc<swtor_story::voice_effects::Settings>>,
    face: Option<swtor_world::face::SpokenLine>,
}

/// The line being said.
struct SpokenNow {
    speaker: Entity,
    voice: Entity,
    /// The face, until the camera is near enough for it to be put on.
    face: Option<swtor_world::face::SpokenLine>,
    age: f32,
    limit: f32,
    /// What the voice's samples were scaled by when it started.
    gain: f32,
    /// Whether the speaker was alive when the line started.
    alive: bool,
}

/// A character near the camera who could say a line.
#[derive(Debug, Clone, PartialEq)]
struct Standing<T> {
    who: T,
    unit: Option<EntityId>,
    /// The records and names the character goes by.
    names: Vec<String>,
    metres: f32,
}

fn last_part(name: &str) -> &str {
    name.rsplit('.').next().unwrap_or(name)
}

/// The nearest character who goes by `wanted`, else the nearest one whose
/// name ends as it does.
fn standing_as<'a, T>(standing: &'a [Standing<T>], wanted: &str) -> Option<&'a Standing<T>> {
    let nearest = |fits: &dyn Fn(&str) -> bool| {
        standing
            .iter()
            .filter(|s| s.names.iter().any(|n| fits(n)))
            .min_by(|a, b| a.metres.total_cmp(&b.metres))
    };
    nearest(&|n| n.eq_ignore_ascii_case(wanted))
        .or_else(|| nearest(&|n| last_part(n).eq_ignore_ascii_case(last_part(wanted))))
}

/// The node a talk starts at.
fn opening_node<'a>(
    c: &'a Conversation,
    opening: &Opening,
    value: &dyn Fn(u64) -> Option<i64>,
) -> Option<&'a Node> {
    match opening {
        Opening::Line(id) => c.node(*id),
        Opening::Tag(tag) | Opening::Transmission(tag) => c.nodes.iter().find(|n| {
            n.ambient_tag == Some(*tag)
                && fmt_swtor::cnv::eval_condition(&n.condition, value) != Truth::False
        }),
    }
}

/// The lines a talk says from `start` on, each with who says it. `who`
/// answers `None` for a line whose speaker is not here. Such a line is left
/// out, and of several lines that could follow, one whose speaker is here is
/// taken. That is how a companion talk picks the companion's own line.
fn plan_lines<T>(
    c: &Conversation,
    start: &Node,
    value: &dyn Fn(u64) -> Option<i64>,
    who: &dyn Fn(&Node) -> Option<T>,
) -> VecDeque<(i64, T)> {
    let mut lines = VecDeque::new();
    let mut seen = HashSet::new();
    let mut at = Some(start);
    while let Some(node) = at {
        if seen.len() >= MOST_NODES || !seen.insert(node.id) {
            break;
        }
        if node.line.is_some()
            && let Some(speaker) = who(node)
        {
            lines.push_back((node.id, speaker));
        }
        let next: Vec<&Node> = node.next.iter().filter_map(|id| c.resolve(*id)).collect();
        at = if next.len() < 2 {
            next.first().copied()
        } else {
            let open = c.weigh_branches(next, value, false);
            open.iter()
                .find(|n| n.line.is_some() && who(n).is_some())
                .or_else(|| open.iter().find(|n| n.line.is_none()))
                .copied()
        };
    }
    lines
}

/// How loud a voice is at `metres` from the camera, from 0 to 1.
fn loudness(metres: f32) -> f32 {
    (1.0 - (metres - FULL_VOICE_METRES) / (VOICE_METRES - FULL_VOICE_METRES)).clamp(0.0, 1.0)
}

/// Reads the asked conversation, and which characters `spawners` place.
fn read_talk(
    install: &tor_vfs::Install,
    catalog: &PrototypeCatalog,
    conversation: &str,
    spawners: Vec<String>,
) -> ReadTalk {
    let words =
        catalog
            .find_conversation(install, conversation)
            .ok()
            .map(|(name, conversation)| {
                let mut ids: Vec<u64> = conversation
                    .nodes
                    .iter()
                    .filter_map(|n| n.speaker)
                    .collect();
                ids.sort_unstable();
                ids.dedup();
                let names = catalog.objects(install, &ids).names;
                let mut speakers = ids
                    .iter()
                    .filter_map(|id| Some((*id, names.get(id)?.to_string())))
                    .collect();
                swtor_story::cutscene::name_from_cast(&conversation, &mut speakers);
                Words {
                    speakers,
                    name,
                    conversation,
                }
            });
    let records = spawners
        .into_iter()
        .map(|fqn| {
            let spawner = viewer::model::Spawner {
                name: String::new(),
                path: String::new(),
                fqn: fqn.clone(),
                kind: swtor_world::spawners::SpawnerKind::Creature,
                encounter: None,
                encounter_instance: None,
                idle: None,
                position: [0.0; 3],
                rotation: fmt_swtor::math::Quat::IDENTITY,
            };
            let placed = catalog
                .spawned_records(install, &spawner)
                .map(|records| records.into_iter().map(|(name, _)| name).collect())
                .unwrap_or_default();
            (fqn, placed)
        })
        .collect();
    ReadTalk { words, records }
}

/// Decodes one line's voice, and its face for a speaker of `body_type`. A
/// droid or a creature has no face to move, and speaks without one.
fn read_line(
    install: &tor_vfs::Install,
    catalog: &PrototypeCatalog,
    lang: &str,
    words: &Words,
    node: i64,
    body_type: &str,
    class: &str,
    female: bool,
) -> ReadLine {
    // An alien's line is in the shared bank of its language.
    let shared = words.conversation.node(node).and_then(|n| n.shared_voice());
    let (bank, sound, path) = match shared {
        Some((bank, sound)) => (bank, sound, fmt_swtor::cnv::shared_bank_path(bank)),
        None => (
            words.name.as_str(),
            node,
            fmt_swtor::cnv::voice_bank_path(lang, &words.name),
        ),
    };
    let voice = install
        .read(&path)
        .and_then(|bytes| bytes.ok())
        .and_then(|bytes| {
            let sounds = fmt_swtor::acb::read(&bytes).ok()?;
            let wem = fmt_swtor::cnv::voice_entries(bank, sound, class, female)
                .iter()
                .find_map(|want| sounds.iter().find(|s| s.name == want.as_str()))?
                .bytes;
            let ogg = fmt_swtor::wwise::to_ogg(wem).ok()?;
            Some(with_tables_read(ogg))
        });
    let face = if voice.is_some() && !body_type.is_empty() {
        swtor_world::face::spoken_line_for_lang(
            install, lang, bank, sound, body_type, class, female,
        )
        .ok()
    } else {
        None
    };
    let effect = voice.is_some().then(|| {
        // Nobody here is a hologram of a scene, and a helmet is part of the
        // look their record names.
        let line = words.conversation.node(node);
        let speaker = line
            .and_then(|n| n.speaker)
            .and_then(|id| words.speakers.get(&id))
            .map(|record| Voice::Character(record.clone()))
            .map(|who| voice::read_styles(install, catalog, &who))
            .unwrap_or_default();
        voice::effect(&swtor_story::voice_effects::Speaker {
            node: line.and_then(|n| n.voice_effect),
            ..speaker
        })
    });
    ReadLine {
        voice,
        effect: effect.flatten(),
        face,
    }
}

fn finished<T>(task: &mut Task<T>) -> Option<T> {
    bevy::tasks::block_on(bevy::tasks::futures_lite::future::poll_once(task))
}

/// Cuts a line. Its face fades out from the pose it is in.
fn hush(
    commands: &mut Commands,
    line: &SpokenNow,
    voices: &mut Query<Option<&mut AudioSink>, With<BackgroundVoice>>,
    faces: &mut Query<&mut FacePlayback>,
) {
    if let Ok(sink) = voices.get_mut(line.voice) {
        if let Some(sink) = sink {
            sink.stop();
        }
        commands.entity(line.voice).try_despawn();
    }
    if let Ok(mut face) = faces.get_mut(line.speaker)
        && face.is_background()
    {
        face.stop();
    }
}

/// Starts the talks asked for, and carries on those under way: voice, face
/// and the next line. A talk ends early when its speaker is taken away, dies
/// or is left behind. An ambient talk also ends when its speaker enters
/// combat. All of them end when the player's own conversation opens.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub fn speak_in_background(
    mut commands: Commands,
    mut speech: ResMut<BackgroundSpeech>,
    game: Res<Game>,
    time: Res<Time>,
    install: Option<Res<viewer::SharedInstall>>,
    catalog: Option<Res<viewer::SharedCatalog>>,
    cameras: Query<&GlobalTransform, With<MainCamera>>,
    bodies: Query<
        (
            Entity,
            &GlobalTransform,
            Option<&NpcSpawner>,
            Option<&Body>,
            Option<&SkinnedBody>,
        ),
        Or<(With<NpcSpawner>, With<SkinnedBody>)>,
    >,
    mut voices: Query<Option<&mut AudioSink>, With<BackgroundVoice>>,
    mut faces: Query<&mut FacePlayback>,
    mut scaled: ResMut<Assets<ScaledAudio>>,
    mut effected: ResMut<Assets<VoiceAudio>>,
) {
    let now = time.elapsed_secs_f64();
    let asked = take_asked();
    if asked.is_empty() && speech.waiting.is_empty() && speech.talks.is_empty() {
        return;
    }
    let speech = &mut *speech;
    speech.waiting.extend(asked.into_iter().map(|ask| Waiting {
        ask,
        asked: now,
        from: now,
    }));
    speech.waiting.retain(|w| now - w.asked < WAIT_SECONDS);
    if game.talk.is_some() {
        for talk in speech.talks.drain(..) {
            if let TalkStage::Speaking {
                current: Some(line),
                ..
            } = &talk.stage
            {
                hush(&mut commands, line, &mut voices, &mut faces);
            }
        }
        return;
    }
    let (Some(install), Some(catalog)) = (install, catalog) else {
        return;
    };
    let Some(ear) = cameras.iter().next().map(|at| at.translation()) else {
        return;
    };
    let class = crate::conversation_class(&game);
    let female = crate::player_female();
    let value = |term: u64| fmt_swtor::cnv::player_term(term, &class, female);
    // Whether the player's missions keep everyone this spawner places away.
    let phased_out = |spawner: &str| {
        let mut of_it = game.npcs.iter().filter(|n| n.record == spawner).peekable();
        of_it.peek().is_some() && of_it.all(|n| n.phased_out)
    };

    // Whoever speaks over the comlink is heard where the player stands.
    let comlink = bodies
        .iter()
        .find(|(.., body, _)| body.is_some_and(|b| b.0 == PLAYER))
        .map(|(own, ..)| own);

    // Those who are saying a line. Nobody says two at once.
    let mut busy: Vec<Entity> = speech
        .talks
        .iter()
        .filter_map(|talk| match &talk.stage {
            TalkStage::Speaking {
                current: Some(line),
                ..
            } => Some(line.speaker),
            _ => None,
        })
        .collect();
    let mut talks = std::mem::take(&mut speech.talks);
    talks.retain_mut(|talk| {
        let bark = matches!(talk.ask.opening, Opening::Line(_));
        let transmission = matches!(talk.ask.opening, Opening::Transmission(_));
        // These two are also heard while their speaker fights or falls.
        let amid_a_fight = bark || transmission;
        if let TalkStage::Reading(task) = &mut talk.stage {
            let Some(read) = finished(task) else {
                return true;
            };
            if speech.records.len() > MOST_SPAWNERS {
                speech.records.clear();
            }
            speech.records.extend(read.records);
            let Some(words) = read.words else {
                println!("background: no conversation {}", talk.ask.conversation);
                return false;
            };
            let standing: Vec<Standing<Entity>> = bodies
                .iter()
                .filter_map(|(who, at, spawner, body, skinned)| {
                    let metres = at.translation().distance(ear);
                    let unit = body.map(|b| b.0);
                    if metres > VOICE_METRES
                        || unit == Some(PLAYER)
                        || spawner.is_some_and(|s| phased_out(&s.0))
                    {
                        return None;
                    }
                    if let Some(id) = unit {
                        let unit = game.world.unit(id)?;
                        if !amid_a_fight && (!unit.alive() || unit.in_combat) {
                            return None;
                        }
                    }
                    let mut names: Vec<String> = Vec::new();
                    if let Some(spawner) = spawner {
                        names.push(spawner.0.clone());
                        names.extend(
                            speech
                                .records
                                .get(&spawner.0)
                                .into_iter()
                                .flatten()
                                .cloned(),
                        );
                    }
                    names.extend(unit.and_then(|id| game.foe_records.get(&id)).cloned());
                    names.extend(skinned.and_then(|s| s.spawner.clone()));
                    Some(Standing {
                        who,
                        unit,
                        names,
                        metres,
                    })
                })
                .collect();
            let c = &words.conversation;
            let Some(start) = opening_node(c, &talk.ask.opening, &value) else {
                println!(
                    "background: {} has no node for {:?}",
                    words.name, talk.ask.opening
                );
                return false;
            };
            // The one the script put the talk on.
            let named = talk
                .ask
                .unit
                .filter(|id| *id != PLAYER)
                .and_then(|id| standing.iter().find(|s| s.unit == Some(id)))
                .or_else(|| standing_as(&standing, talk.ask.target.as_deref()?));
            let lines: VecDeque<(i64, Entity)> = if bark {
                named
                    .filter(|s| !busy.contains(&s.who))
                    .map(|s| (start.id, s.who))
                    .into_iter()
                    .collect()
            } else {
                plan_lines(c, start, &value, &|node| {
                    if node.player {
                        return None;
                    }
                    let record = node.speaker.and_then(|id| words.speakers.get(&id));
                    record
                        .and_then(|record| standing_as(&standing, record))
                        .or_else(|| {
                            // A companion's line is never put on someone else.
                            named.filter(|_| {
                                node.speaker == start.speaker
                                    && !(transmission && record.is_some())
                                    && record.is_none_or(|r| !r.starts_with("npc.companion."))
                            })
                        })
                        .map(|s| s.who)
                        .or_else(|| comlink.filter(|_| transmission))
                })
            };
            if lines.is_empty() {
                // The area may still be dressing its characters.
                if !bark {
                    speech.waiting.push(Waiting {
                        ask: talk.ask.clone(),
                        asked: talk.asked,
                        from: now + RETRY_SECONDS,
                    });
                }
                return false;
            }
            println!("background: {} starts, {} lines", words.name, lines.len());
            talk.stage = TalkStage::Speaking {
                words: Arc::new(words),
                lines,
                coming: None,
                current: None,
            };
        }
        let TalkStage::Speaking {
            words,
            lines,
            coming,
            current,
        } = &mut talk.stage
        else {
            return true;
        };
        // How far a speaker is, unless they can no longer speak.
        let metres_to = |speaker: Entity, was_alive: bool| {
            let (_, at, spawner, body, _) = bodies.get(speaker).ok()?;
            if spawner.is_some_and(|s| phased_out(&s.0)) {
                return None;
            }
            if let Some(body) = body {
                let unit = game.world.unit(body.0)?;
                if (was_alive && !unit.alive()) || (!amid_a_fight && unit.in_combat) {
                    return None;
                }
            }
            let metres = at.translation().distance(ear);
            (metres < LEFT_BEHIND_METRES).then_some(metres)
        };
        if let Some(line) = current {
            line.age += time.delta_secs();
            let Some(metres) = metres_to(line.speaker, line.alive) else {
                hush(&mut commands, line, &mut voices, &mut faces);
                return false;
            };
            if voices.get(line.voice).is_err() {
                // The sound's entity goes when the sound ends.
                *current = None;
            } else if line.age >= line.limit {
                hush(&mut commands, line, &mut voices, &mut faces);
                *current = None;
            } else {
                if let Ok(Some(mut sink)) = voices.get_mut(line.voice) {
                    sink.set_volume(bevy::audio::Volume::Linear(loudness(metres) / line.gain));
                }
                wear_face(&mut commands, line, metres, &faces);
            }
        }
        if current.is_none()
            && let Some((node, speaker, task)) = coming
        {
            if busy.contains(speaker) {
                return true;
            }
            let Some(read) = finished(task) else {
                return true;
            };
            let (node, speaker) = (*node, *speaker);
            *coming = None;
            let Some(metres) = metres_to(speaker, !amid_a_fight) else {
                return false;
            };
            if let Some(voice) = read.voice {
                println!(
                    "background: node {node} of {}, face {}",
                    words.name,
                    read.face
                        .as_ref()
                        .map_or("none".into(), |f| format!("{:.1} s", f.length()))
                );
                let gain = loudness(metres).max(LEAST_GAIN);
                let source = AudioSource {
                    bytes: voice.into(),
                };
                let mut sound = commands.spawn((BackgroundVoice, PlaybackSettings::DESPAWN));
                match read.effect {
                    Some(effect) => sound.insert(AudioPlayer(effected.add(VoiceAudio {
                        source,
                        effect,
                        gain,
                    }))),
                    None => sound.insert(AudioPlayer(scaled.add(ScaledAudio { source, gain }))),
                };
                let sound = sound.id();
                let mut line = SpokenNow {
                    speaker,
                    voice: sound,
                    limit: read
                        .face
                        .as_ref()
                        .map_or(FACELESS_SECONDS, |f| f.length() + OVERRUN_SECONDS),
                    face: read.face,
                    age: 0.0,
                    gain,
                    alive: metres_to(speaker, true).is_some(),
                };
                wear_face(&mut commands, &mut line, metres, &faces);
                busy.push(speaker);
                *current = Some(line);
            } else {
                println!("background: node {node} of {} has no voice", words.name);
            }
        }
        if coming.is_none()
            && let Some((node, speaker)) = lines.pop_front()
        {
            let body_type = bodies
                .get(speaker)
                .ok()
                .and_then(|(.., skinned)| skinned)
                .filter(|_| Some(speaker) != comlink)
                .map(|s| s.body_type.clone())
                .unwrap_or_default();
            let (install, words, class) = (install.0.clone(), words.clone(), class.clone());
            let catalog = catalog.0.clone();
            let lang = crate::active_lang();
            let task = AsyncComputeTaskPool::get().spawn(async move {
                read_line(
                    &install, &catalog, &lang, &words, node, &body_type, &class, female,
                )
            });
            *coming = Some((node, speaker, task));
        }
        current.is_some() || coming.is_some()
    });

    let (due, later): (Vec<Waiting>, Vec<Waiting>) = std::mem::take(&mut speech.waiting)
        .into_iter()
        .partition(|w| w.from <= now);
    speech.waiting = later;
    for waiting in due {
        if talks.len() >= MOST_TALKS || talks.iter().any(|t| t.ask == waiting.ask) {
            continue;
        }
        // A bark's speaker is known by its unit.
        let mut spawners: Vec<String> = match waiting.ask.opening {
            Opening::Line(_) => Vec::new(),
            Opening::Tag(_) | Opening::Transmission(_) => bodies
                .iter()
                .filter(|(_, at, ..)| at.translation().distance(ear) < LEFT_BEHIND_METRES)
                .filter_map(|(_, _, spawner, ..)| spawner)
                .filter(|s| !speech.records.contains_key(&s.0))
                .map(|s| s.0.clone())
                .collect(),
        };
        spawners.sort_unstable();
        spawners.dedup();
        let (install, catalog) = (install.0.clone(), catalog.0.clone());
        let conversation = waiting.ask.conversation.clone();
        let task = AsyncComputeTaskPool::get()
            .spawn(async move { read_talk(&install, &catalog, &conversation, spawners) });
        talks.push(BackgroundTalk {
            ask: waiting.ask,
            asked: waiting.asked,
            stage: TalkStage::Reading(task),
        });
    }
    speech.talks = talks;
}

/// Puts the line's face on its speaker once the camera is near enough, as
/// far into the line as the voice is. A face from the player's own scene or
/// from a test stays.
fn wear_face(
    commands: &mut Commands,
    line: &mut SpokenNow,
    metres: f32,
    faces: &Query<&mut FacePlayback>,
) {
    if metres > FACE_METRES || faces.get(line.speaker).is_ok_and(|f| !f.is_background()) {
        return;
    }
    if let Some(face) = line.face.take()
        && line.age < face.length()
    {
        commands
            .entity(line.speaker)
            .try_insert(FacePlayback::background(face, line.age));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(id: i64, speaker: Option<u64>, says: bool, next: &[i64]) -> Node {
        Node {
            id,
            speaker,
            next: next.to_vec(),
            line: says.then(|| ("str.cnv.test".into(), id as u64)),
            ..Default::default()
        }
    }

    fn plan(c: &Conversation, start: i64, here: &[u64]) -> Vec<(i64, u64)> {
        plan_lines(c, c.node(start).unwrap(), &|_| None, &|n| {
            n.speaker.filter(|s| here.contains(s))
        })
        .into()
    }

    #[test]
    fn an_ambient_line_names_its_conversation_and_its_tag() {
        // The name and the tag of a Tython companion line, as the game has
        // them.
        assert_eq!(
            ambient_line("cnv.location.tython.ambient.cc_poi_barks.forge_rem"),
            Some((
                "cnv.location.tython.ambient.cc_poi_barks",
                -6729554921632447809
            ))
        );
        assert_eq!(ambient_line("Play_vo_guard"), None);
        assert_eq!(ambient_line("cnv.line"), None);
    }

    #[test]
    fn a_bark_event_reads_back_and_other_events_are_none() {
        let event = bark_event("cnv.misc.combat.cc.jedi_knight.kira_carsen", 124);
        assert_eq!(
            bark_of(&event),
            Some(("cnv.misc.combat.cc.jedi_knight.kira_carsen", 124))
        );
        assert_eq!(bark_of("Play_voc_grunt_pain_light"), None);
        assert_eq!(bark_of("cnv.misc.combat"), None);
    }

    #[test]
    fn a_talk_starts_at_the_node_with_its_tag() {
        let mut tagged = node(5, Some(1), true, &[]);
        tagged.ambient_tag = Some(77);
        let c = Conversation {
            nodes: vec![node(1, Some(1), true, &[5]), tagged],
            ..Default::default()
        };
        let at = |opening: Opening| opening_node(&c, &opening, &|_| None).map(|n| n.id);
        assert_eq!(at(Opening::Tag(77)), Some(5));
        assert_eq!(at(Opening::Tag(78)), None);
        assert_eq!(at(Opening::Line(1)), Some(1));
        assert_eq!(at(Opening::Transmission(77)), Some(5));
    }

    #[test]
    fn speakers_take_turns_through_the_silent_nodes() {
        // The shape of the talk outside the Sith Academy.
        let c = Conversation {
            nodes: vec![
                node(1, Some(1), true, &[2]),
                node(2, None, false, &[3]),
                node(3, Some(2), true, &[4]),
                node(4, None, false, &[5]),
                node(5, Some(3), true, &[]),
            ],
            ..Default::default()
        };
        assert_eq!(plan(&c, 1, &[1, 2, 3]), [(1, 1), (3, 2), (5, 3)]);
        assert_eq!(plan(&c, 1, &[1, 3]), [(1, 1), (5, 3)], "one is not here");
        assert!(plan(&c, 1, &[]).is_empty());
    }

    #[test]
    fn a_companion_talk_takes_the_line_of_the_companion_who_is_here() {
        let c = Conversation {
            nodes: vec![
                node(5, Some(9), false, &[6]),
                node(6, None, false, &[7, 30]),
                node(7, Some(1), true, &[]),
                node(30, Some(2), true, &[]),
            ],
            ..Default::default()
        };
        assert_eq!(plan(&c, 5, &[2]), [(30, 2)]);
        assert_eq!(plan(&c, 5, &[1]), [(7, 1)]);
        assert!(plan(&c, 5, &[3]).is_empty());
    }

    #[test]
    fn a_talk_that_loops_back_ends() {
        let c = Conversation {
            nodes: vec![node(1, Some(1), true, &[2]), node(2, Some(1), true, &[1])],
            ..Default::default()
        };
        assert_eq!(plan(&c, 1, &[1]), [(1, 1), (2, 1)]);
    }

    #[test]
    fn the_nearest_of_the_right_name_speaks() {
        let standing = |who: u8, name: &str, metres: f32| Standing {
            who,
            unit: None,
            names: vec!["spn.area.someone".into(), name.into()],
            metres,
        };
        let here = [
            standing(1, "npc.a.guard", 9.0),
            standing(2, "npc.a.guard", 4.0),
            standing(3, "npc.b.guard", 1.0),
        ];
        let who = |wanted: &str| standing_as(&here, wanted).map(|s| s.who);
        assert_eq!(who("npc.a.guard"), Some(2), "a whole name wins");
        assert_eq!(who("npc.c.Guard"), Some(3));
        assert_eq!(who("npc.a.guard_captain"), None);
    }

    #[test]
    fn a_voice_fades_with_distance() {
        assert_eq!(loudness(2.0), 1.0);
        assert!((loudness(25.5) - 0.5).abs() < 1e-5);
        assert_eq!(loudness(80.0), 0.0);
    }
}
