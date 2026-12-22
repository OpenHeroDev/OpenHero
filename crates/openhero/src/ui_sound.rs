//! Interface sounds: the clicks, window sounds, rollovers and loops that
//! SWTOR's interface movies ask for.
//!
//! Every movie plays a sound by calling `ExternalInterface.call("cmdPlaySound",
//! eventName)`, where the name is a Wwise event such as
//! `play_gui_interface_buttonclick`. The host queues the name with
//! [`request`]. [`play_ui_sounds`] looks the event up in the sound banks,
//! decodes its sound files on a worker the first time, and plays them in
//! stereo at the interface volume.
//!
//! An event plays each of its layers the way the bank says. A layer may
//! wait before it starts, fade in, and repeat a number of times or until a
//! stop event names it (`drive_ui_layers`). A stop event fades out or ends
//! every playing layer whose objects include the one it names.
//!
//! The banks are read at start-up on a worker (`start_ui_banks`), because
//! the character select screen needs them before any area has loaded.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use bevy::audio::{AudioPlayer, AudioSink, AudioSource, PlaybackSettings, Volume};
use bevy::prelude::*;
use bevy::tasks::{AsyncComputeTaskPool, Task};
use swtor_world::sfx::{EventLayer, Gap, Repeat, SoundBanks, SoundRef, StopTarget};
use viewer::tune::Tunable;
use viewer_music::sfx::SfxBanks;

/// How long a request waits for the banks before it is dropped. This is our
/// choice.
const REQUEST_LIFETIME: Duration = Duration::from_millis(1500);

/// The shortest time between two plays of one event. This is our choice; it
/// stops a rollover that fires every frame from turning into a buzz.
const REPEAT_GAP: Duration = Duration::from_millis(60);

/// The most interface sounds that play at once. This is our choice.
const MOST_UI_SOUNDS: usize = 8;

/// The most layers of one event that are decoded. This is our choice.
const MOST_LAYERS: usize = 4;

/// The most variants of one layer that are decoded. This is our choice.
const MOST_CHOICES: usize = 4;

/// The events decoded as soon as the banks are read, so the first click is
/// not late.
const PREWARM: [&str; 10] = [
    "play_gui_interface_rollover",
    "play_gui_interface_buttonclick",
    "play_gui_interface_buttonrelease",
    "play_gui_interface_buttonclick_small",
    "play_gui_interface_generalwindowopen",
    "play_gui_interface_generalwindowclose",
    "play_gui_interface_windowtab",
    "play_gui_interface_dropdown",
    "play_gui_interface_error",
    "play_gui_interface_contextmenu_popup",
];

/// Asks for an interface sound by its Wwise event name. A stop event's name
/// works too.
pub(crate) fn request(event: &str) {
    viewer::ui_sound::request(event);
}

/// Action Mode tactile audio cues mapped to verified SWTOR Wwise sound events.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ActionSoundCue {
    /// Standard directional block impact.
    BlockClash,
    /// Timed Perfect Block (within 250 ms): clash plus resonant deflect chime.
    PerfectBlockChime,
    /// Bash hit that interrupted an enemy cast or channel.
    BashInterruptChime,
    /// Bash hit without an interrupt.
    BashHit,
    /// Roll Dodge cloth/air whoosh.
    RollDodgeWhoosh,
    /// Low thud when attempting a dodge, bash, or break-free without enough stamina.
    StaminaLowThud,
    /// Distinct shatter cue when breaking free of crowd control.
    BreakFreeShatter,
    /// Crisp weapon-shift cue on Dual 5+1 Bar Swap.
    BarSwapShift,
}

/// Returns the `(ui_event, spatial_event, spatial_gain)` tuple for an
/// [`ActionSoundCue`], using verified SWTOR Wwise bank event names.
pub(crate) fn action_cue_events(
    cue: ActionSoundCue,
) -> (Option<&'static str>, Option<(&'static str, f32)>) {
    use swtor_world::combat_audio as ca;
    match cue {
        ActionSoundCue::BlockClash => (None, Some((ca::SABER_CLASH, 0.70))),
        ActionSoundCue::PerfectBlockChime => (
            Some("play_gui_interface_buttonclick"),
            Some((ca::DEFLECTION_CAST, 0.85)),
        ),
        ActionSoundCue::BashInterruptChime => (
            Some("play_gui_interface_windowtab"),
            Some((ca::SHIELD_ABSORB, 0.80)),
        ),
        ActionSoundCue::BashHit => (None, Some((ca::CHOKE_CRUNCH, 0.55))),
        ActionSoundCue::RollDodgeWhoosh => (None, Some((ca::ARMOR_FOLEY, 0.50))),
        ActionSoundCue::StaminaLowThud => (
            Some("play_gui_interface_error"),
            Some((ca::BODY_LAND, 0.45)),
        ),
        ActionSoundCue::BreakFreeShatter => (
            Some("play_gui_interface_generalwindowopen"),
            Some((ca::DEFLECTION_CAST, 0.90)),
        ),
        ActionSoundCue::BarSwapShift => (
            Some("play_gui_interface_windowtab"),
            Some((ca::ARMOR_FOLEY, 0.35)),
        ),
    }
}

/// Dispatches an [`ActionSoundCue`] to the UI sound queue and optional 3D
/// combat sound queue at `pos`.
pub(crate) fn play_action_cue(
    cue: ActionSoundCue,
    pos: Vec3,
    combat_sounds: &mut viewer_bodies::driven::CombatSoundQueue,
) {
    let (ui_ev, spatial_ev) = action_cue_events(cue);
    if let Some(ev) = ui_ev {
        request(ev);
    }
    if let Some((ev, gain)) = spatial_ev {
        combat_sounds
            .0
            .push(viewer_bodies::driven::CombatSoundEvent::one_shot(
                ev, pos, gain,
            ));
    }
}

/// Marks a playing interface sound.
#[derive(Component)]
pub(crate) struct UiSound;

/// The bank objects a playing sound or a layer driver belongs to, from the
/// play action's target down to the layer. A stop event that names any of
/// them ends it.
#[derive(Component)]
pub(crate) struct UiVoice {
    path: Vec<u32>,
}

/// Plays one layer that waits, repeats, or both.
#[derive(Component)]
pub(crate) struct UiLayerDriver {
    choices: Vec<Handle<AudioSource>>,
    /// Plays still to start; `None` plays until stopped.
    remaining: Option<u16>,
    gap: Gap,
    /// When the next play may start, in seconds of app time.
    next_at: f64,
    /// The sound playing now, and whether it has been seen alive yet (a
    /// sound spawned this frame is not in queries until the next).
    current: Option<(Entity, bool, f64)>,
    volume: f32,
    fade_in: f32,
    /// The one variant loops on its own entity (a seamless loop).
    looping_entity: bool,
}

/// Ramps a playing sound's volume, and ends it at the end of a fade-out.
#[derive(Component)]
pub(crate) struct UiFade {
    elapsed: f32,
    duration: f32,
    from: f32,
    to: f32,
    despawn: bool,
}

/// The worker reading the banks at start-up.
#[derive(Resource)]
pub(crate) struct UiBanksLoad(Task<Result<SoundBanks, String>>);

/// One decoded layer: its variants as Ogg bytes.
type Decoded = Vec<Vec<u8>>;

/// One layer, ready to play.
#[derive(Clone)]
struct CachedLayer {
    path: Vec<u32>,
    choices: Vec<Handle<AudioSource>>,
    repeat: Repeat,
    delay: f32,
    fade_in: f32,
}

/// What one event looks up as, once known.
#[derive(Default, Resource)]
pub(crate) struct UiSounds {
    /// Each event's layers. An empty list means the event plays nothing.
    by_event: HashMap<String, Vec<CachedLayer>>,
    /// Events being decoded now, with their layers' settings and whether to
    /// play them when done.
    #[allow(clippy::type_complexity)]
    pending: HashMap<String, (Task<Vec<Decoded>>, Vec<EventLayer>, Option<Instant>)>,
    last_played: HashMap<String, Instant>,
    prewarmed: bool,
}

/// Starts reading the sound banks on a worker.
pub(crate) fn start_ui_banks(
    mut commands: Commands,
    shared: Option<Res<viewer::SharedInstall>>,
) {
    let install = crate::armory::open_or_shared_install(&mut commands, shared.as_deref());
    let task = AsyncComputeTaskPool::get().spawn(async move {
        let install = install.ok_or_else(|| "no game install found".to_string())?;
        SoundBanks::load_from_install(install)
    });
    commands.insert_resource(UiBanksLoad(task));
}

/// Hands the banks over once the worker has read them.
pub(crate) fn finish_ui_banks(
    mut commands: Commands,
    load: Option<ResMut<UiBanksLoad>>,
    have: Option<Res<SfxBanks>>,
    mut game: ResMut<crate::Game>,
) {
    let Some(mut load) = load else { return };
    let Some(answer) = bevy::tasks::block_on(bevy::tasks::poll_once(&mut load.0)) else {
        return;
    };
    commands.remove_resource::<UiBanksLoad>();
    match answer {
        Ok(banks) => {
            if have.is_none() {
                let line = format!("ui sounds: {} events read", banks.event_count());
                println!("{line}");
                game.log.push(line);
                commands.insert_resource(SfxBanks(std::sync::Arc::new(banks)));
            }
        }
        Err(error) => {
            eprintln!("ui sounds: {error}");
            game.log.push(format!("ui sounds: {error}"));
        }
    }
}

/// Whether a request is too old to play.
fn expired(at: Instant, now: Instant) -> bool {
    now.saturating_duration_since(at) > REQUEST_LIFETIME
}

/// Whether an event that last played at `last` may play again at `now`.
fn throttled(last: Option<Instant>, now: Instant) -> bool {
    last.is_some_and(|l| now.saturating_duration_since(l) < REPEAT_GAP)
}

/// Which of an event's layers and variants to decode: the first
/// [`MOST_LAYERS`] layers and the first [`MOST_CHOICES`] variants of each.
fn decode_plan(layers: Vec<EventLayer>) -> Vec<EventLayer> {
    layers
        .into_iter()
        .filter(|l| !l.choices.is_empty())
        .take(MOST_LAYERS)
        .map(|mut l| {
            l.choices.truncate(MOST_CHOICES);
            l
        })
        .collect()
}

/// The seconds to wait for a gap, with its random offset.
fn gap_seconds(base_ms: f32, min_ms: f32, max_ms: f32) -> f64 {
    let (lo, hi) = (min_ms.min(max_ms), min_ms.max(max_ms));
    let spread = if hi > lo {
        let pick = viewer_music::sfx::fastrand_index(1000) as f32 / 1000.0;
        lo + (hi - lo) * pick
    } else {
        lo
    };
    f64::from((base_ms + spread).max(0.0)) / 1000.0
}

/// Whether a voice with these objects is named by a stop.
fn stopped_by(path: &[u32], stop: &StopTarget) -> bool {
    path.contains(&stop.target)
}

fn logging() -> bool {
    std::env::var("OPENHERO_UI_SOUND_LOG").is_ok_and(|v| v == "1")
}

/// Spawns one play of a layer's variant.
fn spawn_sound(
    commands: &mut Commands,
    handle: Handle<AudioSource>,
    path: &[u32],
    volume: f32,
    fade_in: f32,
    looping: bool,
) -> Entity {
    let settings = if looping {
        PlaybackSettings::LOOP
    } else {
        PlaybackSettings::DESPAWN
    };
    let start = if fade_in > 0.02 { 0.0 } else { volume };
    let mut e = commands.spawn((
        UiSound,
        UiVoice {
            path: path.to_vec(),
        },
        AudioPlayer(handle),
        settings.with_volume(Volume::Linear(start)),
    ));
    if fade_in > 0.02 {
        e.insert(UiFade {
            elapsed: 0.0,
            duration: fade_in,
            from: 0.0,
            to: volume,
            despawn: false,
        });
    }
    e.id()
}

/// Starts each layer of an event: at once when it plays once without a
/// delay, or through a driver otherwise. Returns how many sounds started
/// now.
fn play_layers(commands: &mut Commands, layers: &[CachedLayer], volume: f32, now: f64) -> usize {
    let mut started = 0;
    for layer in layers {
        if layer.choices.is_empty() {
            continue;
        }
        let (remaining, gap) = match layer.repeat {
            Repeat::Once => (Some(1), Gap::BackToBack),
            Repeat::Times { count, gap } => (Some(count.max(1)), gap),
            Repeat::Forever { gap } => (None, gap),
        };
        if remaining == Some(1) && layer.delay <= 0.0 {
            let pick = viewer_music::sfx::fastrand_index(layer.choices.len());
            spawn_sound(
                commands,
                layer.choices[pick].clone(),
                &layer.path,
                volume,
                layer.fade_in,
                false,
            );
            started += 1;
            continue;
        }
        let looping_entity =
            remaining.is_none() && layer.choices.len() == 1 && gap == Gap::BackToBack;
        commands.spawn((
            UiVoice {
                path: layer.path.clone(),
            },
            UiLayerDriver {
                choices: layer.choices.clone(),
                remaining,
                gap,
                next_at: now + f64::from(layer.delay),
                current: None,
                volume,
                fade_in: layer.fade_in,
                looping_entity,
            },
        ));
    }
    started
}

/// Starts the decoding of one event's sounds on a worker. Returns false when
/// the event has nothing to play.
fn start_decode(
    sounds: &mut UiSounds,
    banks: &SfxBanks,
    install: &viewer::SharedInstall,
    key: &str,
    play_at: Option<Instant>,
) -> bool {
    let plan = decode_plan(banks.0.event_layers(key));
    if plan.is_empty() {
        sounds.by_event.insert(key.to_string(), Vec::new());
        return false;
    }
    let refs: Vec<Vec<SoundRef>> = plan.iter().map(|l| l.choices.clone()).collect();
    let banks = banks.0.clone();
    let install = install.0.clone();
    let task = AsyncComputeTaskPool::get().spawn(async move {
        refs.into_iter()
            .map(|choices| {
                choices
                    .into_iter()
                    .filter_map(|s| banks.ogg(&install, s).ok())
                    .collect::<Decoded>()
            })
            .collect::<Vec<Decoded>>()
    });
    sounds.pending.insert(key.to_string(), (task, plan, play_at));
    true
}

/// Fades out or ends every voice a stop event names.
fn apply_stops(
    commands: &mut Commands,
    stops: &[StopTarget],
    voices: &Query<(Entity, &UiVoice, Has<UiLayerDriver>, Option<&AudioSink>)>,
) {
    for stop in stops {
        for (entity, voice, is_driver, sink) in voices {
            if !stopped_by(&voice.path, stop) {
                continue;
            }
            let fade = stop.fade_ms as f32 / 1000.0;
            if is_driver || fade <= 0.02 {
                commands.entity(entity).try_despawn();
            } else {
                let from = sink.map_or(1.0, |s| s.volume().to_linear());
                commands.entity(entity).insert(UiFade {
                    elapsed: 0.0,
                    duration: fade,
                    from,
                    to: 0.0,
                    despawn: true,
                });
            }
        }
    }
}

/// Plays the interface sounds the movies and panels asked for.
#[allow(clippy::too_many_arguments)]
pub(crate) fn play_ui_sounds(
    mut commands: Commands,
    time: Res<Time>,
    mut sounds: ResMut<UiSounds>,
    banks: Option<Res<SfxBanks>>,
    install: Option<Res<viewer::SharedInstall>>,
    mut audio: ResMut<Assets<AudioSource>>,
    playing: Query<(), With<UiSound>>,
    voices: Query<(Entity, &UiVoice, Has<UiLayerDriver>, Option<&AudioSink>)>,
    loading: Query<(), With<crate::LoadingScreen>>,
) {
    let now = Instant::now();
    let app_now = time.elapsed_secs_f64();
    let volume = viewer::tune::Music::current()
        .interface_volume
        .clamp(0.0, 2.0);
    let mut count = playing.iter().count();

    finish_decodes(&mut sounds, &mut audio, &mut commands, volume, now, app_now, &mut count);

    if !loading.is_empty() {
        let _ = viewer::ui_sound::take();
        return;
    }

    // Requests: the banks and the install must be there to answer them.
    let (Some(banks), Some(install)) = (banks, install) else {
        viewer::ui_sound::retain(|at| !expired(*at, now));
        return;
    };
    if !sounds.prewarmed {
        sounds.prewarmed = true;
        for name in PREWARM {
            start_decode(&mut sounds, &banks, &install, name, None);
        }
    }
    let requests = viewer::ui_sound::take();
    for (name, at) in requests {
        if expired(at, now) {
            continue;
        }
        let key = name.to_ascii_lowercase();
        let stops = banks.0.event_stops(&key);
        if !stops.is_empty() {
            if logging() {
                eprintln!("ui sound {key}: stops {} object(s)", stops.len());
            }
            apply_stops(&mut commands, &stops, &voices);
        }
        if throttled(sounds.last_played.get(&key).copied(), now) {
            continue;
        }
        if let Some(layers) = sounds.by_event.get(&key) {
            if layers.is_empty() || count >= MOST_UI_SOUNDS {
                continue;
            }
            let layers = layers.clone();
            count += play_layers(&mut commands, &layers, volume, app_now);
            sounds.last_played.insert(key, now);
            continue;
        }
        if let Some((_, _, play_at)) = sounds.pending.get_mut(&key) {
            *play_at = Some(at);
            continue;
        }
        if !start_decode(&mut sounds, &banks, &install, &key, Some(at)) && stops.is_empty() {
            if logging() {
                eprintln!("ui sound {key}: no such event");
            } else {
                debug!("ui sound {key}: no such event");
            }
        }
    }
}

/// Moves each finished decode into the cache and plays it when it was asked
/// for.
fn finish_decodes(
    sounds: &mut UiSounds,
    audio: &mut Assets<AudioSource>,
    commands: &mut Commands,
    volume: f32,
    now: Instant,
    app_now: f64,
    count: &mut usize,
) {
    let keys: Vec<String> = sounds.pending.keys().cloned().collect();
    for key in keys {
        let Some((task, _, _)) = sounds.pending.get_mut(&key) else {
            continue;
        };
        let Some(decoded) = bevy::tasks::block_on(bevy::tasks::poll_once(task)) else {
            continue;
        };
        let (_, plan, play_at) = sounds.pending.remove(&key).expect("pending entry");
        let layers: Vec<CachedLayer> = plan
            .into_iter()
            .zip(decoded)
            .map(|(meta, choices)| CachedLayer {
                path: meta.path,
                choices: choices
                    .into_iter()
                    .map(|ogg| audio.add(AudioSource { bytes: ogg.into() }))
                    .collect(),
                repeat: meta.repeat,
                delay: meta.delay_ms as f32 / 1000.0,
                fade_in: meta.fade_in_ms as f32 / 1000.0,
            })
            .filter(|l| !l.choices.is_empty())
            .collect();
        if logging() {
            for l in &layers {
                eprintln!(
                    "ui sound {key}: layer of {} variant(s), {:?}, delay {} s, fade-in {} s",
                    l.choices.len(),
                    l.repeat,
                    l.delay,
                    l.fade_in
                );
            }
        }
        if let Some(at) = play_at
            && !expired(at, now)
            && !throttled(sounds.last_played.get(&key).copied(), now)
            && *count < MOST_UI_SOUNDS
        {
            *count += play_layers(commands, &layers, volume, app_now);
            sounds.last_played.insert(key.clone(), now);
        }
        sounds.by_event.insert(key, layers);
    }
}

/// Starts each driven layer's plays when their time comes, and ends the
/// driver after its last play.
pub(crate) fn drive_ui_layers(
    mut commands: Commands,
    time: Res<Time>,
    mut drivers: Query<(Entity, &UiVoice, &mut UiLayerDriver)>,
    alive: Query<(), With<UiSound>>,
) {
    let now = time.elapsed_secs_f64();
    for (entity, voice, mut d) in &mut drivers {
        // Has the sound playing now ended?
        let mut ended_now = false;
        if let Some((sound, seen, started)) = d.current {
            if alive.contains(sound) {
                d.current = Some((sound, true, started));
            } else if seen || now - started > 2.0 {
                d.current = None;
                ended_now = true;
            }
        }
        if ended_now && let Gap::AfterEnd { base_ms, min_ms, max_ms } = d.gap {
            d.next_at = now + gap_seconds(base_ms, min_ms, max_ms);
        }
        if d.remaining == Some(0) {
            // A trigger-rate layer has nothing to wait for; the others end
            // when their last play does.
            if d.current.is_none() || matches!(d.gap, Gap::StartToStart { .. }) {
                commands.entity(entity).try_despawn();
            }
            continue;
        }
        if d.looping_entity && d.current.is_some() {
            continue;
        }
        let ready = now >= d.next_at
            && match d.gap {
                Gap::StartToStart { .. } => true,
                Gap::BackToBack | Gap::AfterEnd { .. } => d.current.is_none(),
            };
        if !ready {
            continue;
        }
        let pick = viewer_music::sfx::fastrand_index(d.choices.len());
        let sound = spawn_sound(
            &mut commands,
            d.choices[pick].clone(),
            &voice.path,
            d.volume,
            d.fade_in,
            d.looping_entity,
        );
        // Only the first play fades in.
        d.fade_in = 0.0;
        d.current = Some((sound, false, now));
        if let Gap::StartToStart { base_ms, min_ms, max_ms } = d.gap {
            d.next_at = now + gap_seconds(base_ms, min_ms, max_ms);
        }
        if let Some(n) = d.remaining.as_mut() {
            *n = n.saturating_sub(1);
        }
    }
}

/// Moves each fading sound's volume along, and ends it after a fade-out.
pub(crate) fn step_ui_fades(
    mut commands: Commands,
    time: Res<Time>,
    mut fades: Query<(Entity, &mut UiFade, Option<&mut AudioSink>)>,
) {
    let dt = time.delta_secs();
    for (entity, mut f, sink) in &mut fades {
        f.elapsed += dt;
        let t = (f.elapsed / f.duration.max(0.001)).clamp(0.0, 1.0);
        if let Some(mut sink) = sink {
            sink.set_volume(Volume::Linear(f.from + (f.to - f.from) * t));
        }
        if t >= 1.0 {
            if f.despawn {
                commands.entity(entity).try_despawn();
            } else {
                commands.entity(entity).remove::<UiFade>();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sref(n: u32) -> SoundRef {
        SoundRef {
            source: n,
            media_bank: 1,
            stream_type: 0,
        }
    }

    fn layer(choices: Vec<SoundRef>) -> EventLayer {
        EventLayer {
            path: vec![1],
            choices,
            repeat: Repeat::Once,
            delay_ms: 0,
            fade_in_ms: 0,
        }
    }

    #[test]
    fn a_request_expires_after_its_lifetime() {
        let t0 = Instant::now();
        assert!(!expired(t0, t0 + Duration::from_millis(1400)));
        assert!(expired(t0, t0 + Duration::from_millis(1600)));
    }

    #[test]
    fn an_event_is_throttled_only_just_after_it_played() {
        let t0 = Instant::now();
        assert!(!throttled(None, t0));
        assert!(throttled(Some(t0), t0 + Duration::from_millis(30)));
        assert!(!throttled(Some(t0), t0 + Duration::from_millis(80)));
    }

    #[test]
    fn the_decode_plan_caps_layers_and_variants_and_drops_empty_layers() {
        let layers = vec![
            layer((0..9).map(sref).collect()),
            layer(vec![]),
            layer(vec![sref(20)]),
            layer(vec![sref(30)]),
            layer(vec![sref(40)]),
            layer(vec![sref(50)]),
        ];
        let plan = decode_plan(layers);
        assert_eq!(plan.len(), MOST_LAYERS);
        assert_eq!(plan[0].choices.len(), MOST_CHOICES);
        assert_eq!(plan[1].choices, vec![sref(20)]);
    }

    #[test]
    fn a_stop_names_a_voice_by_any_object_on_its_path() {
        let path = [10, 20, 30];
        assert!(stopped_by(&path, &StopTarget { target: 20, fade_ms: 0 }));
        assert!(!stopped_by(&path, &StopTarget { target: 40, fade_ms: 0 }));
    }

    #[test]
    fn a_gap_adds_an_offset_within_its_range() {
        for _ in 0..50 {
            let s = gap_seconds(3000.0, 0.0, 4000.0);
            assert!((3.0..=7.0).contains(&s), "{s}");
        }
        assert_eq!(gap_seconds(4000.0, 0.0, 0.0), 4.0);
    }

    #[test]
    fn action_cues_map_to_verified_non_empty_events() {
        let cues = [
            ActionSoundCue::BlockClash,
            ActionSoundCue::PerfectBlockChime,
            ActionSoundCue::BashInterruptChime,
            ActionSoundCue::BashHit,
            ActionSoundCue::RollDodgeWhoosh,
            ActionSoundCue::StaminaLowThud,
            ActionSoundCue::BreakFreeShatter,
            ActionSoundCue::BarSwapShift,
        ];
        for cue in cues {
            let (ui_ev, spatial_ev) = action_cue_events(cue);
            assert!(
                ui_ev.is_some() || spatial_ev.is_some(),
                "cue {cue:?} must emit at least one sound"
            );
            if let Some(ev) = ui_ev {
                assert!(!ev.is_empty());
            }
            if let Some((ev, gain)) = spatial_ev {
                assert!(!ev.is_empty());
                assert!(gain > 0.0 && gain <= 1.0);
            }
        }
    }

    #[test]
    fn blank_requests_are_ignored() {
        let _ = viewer::ui_sound::take();
        request("   ");
        request("");
        assert!(viewer::ui_sound::take().is_empty());
        request(" play_gui_interface_error ");
        let inbox = viewer::ui_sound::take();
        assert_eq!(inbox.len(), 1);
        assert_eq!(inbox[0].0, "play_gui_interface_error");
    }
}
