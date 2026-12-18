//! Interface sounds: the clicks, window sounds and rollovers that SWTOR's
//! interface movies ask for.
//!
//! Every movie plays a sound by calling `ExternalInterface.call("cmdPlaySound",
//! eventName)`, where the name is a Wwise event such as
//! `play_gui_interface_buttonclick`. The host queues the name with
//! [`request`]. [`play_ui_sounds`] looks the event up in the sound banks,
//! decodes its sound files on a worker the first time, and plays them in
//! stereo at the interface volume.
//!
//! The banks are read at start-up on a worker (`start_ui_banks`), because
//! the character select screen needs them before any area has loaded.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use bevy::audio::{AudioPlayer, AudioSource, PlaybackSettings, Volume};
use bevy::prelude::*;
use bevy::tasks::{AsyncComputeTaskPool, Task};
use swtor_world::sfx::{SoundBanks, SoundRef};
use viewer::tune::Tunable;
use viewer_music::sfx::SfxBanks;

/// How long a request waits for the banks before it is dropped, in seconds.
/// This is our choice.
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

static INBOX: Mutex<Vec<(String, Instant)>> = Mutex::new(Vec::new());

/// Asks for an interface sound by its Wwise event name.
pub(crate) fn request(event: &str) {
    let event = event.trim();
    if event.is_empty() {
        return;
    }
    if let Ok(mut inbox) = INBOX.lock() {
        // The inbox cannot grow without bound while the banks are loading.
        if inbox.len() < 64 {
            inbox.push((event.to_string(), Instant::now()));
        }
    }
}

/// Marks a playing interface sound.
#[derive(Component)]
pub(crate) struct UiSound;

/// The worker reading the banks at start-up.
#[derive(Resource)]
pub(crate) struct UiBanksLoad(Task<Result<SoundBanks, String>>);

/// One decoded layer: its variants as Ogg bytes.
type Layer = Vec<Vec<u8>>;

/// What one event looks up as, once known.
#[derive(Default, Resource)]
pub(crate) struct UiSounds {
    /// Each event's layers, each a list of variants. An empty list means the
    /// event has no sound.
    by_event: HashMap<String, Vec<Vec<Handle<AudioSource>>>>,
    /// Events being decoded now, with whether to play them when done.
    pending: HashMap<String, (Task<Vec<Layer>>, Option<Instant>)>,
    last_played: HashMap<String, Instant>,
    prewarmed: bool,
}

/// Starts reading the sound banks on a worker.
pub(crate) fn start_ui_banks(mut commands: Commands) {
    let task = AsyncComputeTaskPool::get().spawn(async move {
        let root = tor_vfs::Install::find().ok_or("no game install found")?;
        SoundBanks::load(&root)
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
fn decode_plan(layers: &[Vec<SoundRef>]) -> Vec<Vec<SoundRef>> {
    layers
        .iter()
        .filter(|l| !l.is_empty())
        .take(MOST_LAYERS)
        .map(|l| l.iter().copied().take(MOST_CHOICES).collect())
        .collect()
}

fn logging() -> bool {
    std::env::var("OPENHERO_UI_SOUND_LOG").is_ok_and(|v| v == "1")
}

fn play_layers(
    commands: &mut Commands,
    layers: &[Vec<Handle<AudioSource>>],
    volume: f32,
) -> usize {
    let mut played = 0;
    for choices in layers {
        if choices.is_empty() {
            continue;
        }
        let pick = viewer_music::sfx::fastrand_index(choices.len());
        commands.spawn((
            UiSound,
            AudioPlayer(choices[pick].clone()),
            PlaybackSettings::DESPAWN.with_volume(Volume::Linear(volume)),
        ));
        played += 1;
    }
    played
}

/// Starts the decoding of one event's sounds on a worker.
fn start_decode(
    sounds: &mut UiSounds,
    banks: &SfxBanks,
    install: &viewer::SharedInstall,
    key: &str,
    play_at: Option<Instant>,
) {
    let plan = decode_plan(&banks.0.event(key));
    if plan.is_empty() {
        if logging() {
            eprintln!("ui sound {key}: no such event");
        } else {
            debug!("ui sound {key}: no such event");
        }
        sounds.by_event.insert(key.to_string(), Vec::new());
        return;
    }
    let banks = banks.0.clone();
    let install = install.0.clone();
    let task = AsyncComputeTaskPool::get().spawn(async move {
        plan.into_iter()
            .map(|choices| {
                choices
                    .into_iter()
                    .filter_map(|s| banks.ogg(&install, s).ok())
                    .collect::<Layer>()
            })
            .filter(|l| !l.is_empty())
            .collect::<Vec<Layer>>()
    });
    sounds.pending.insert(key.to_string(), (task, play_at));
}

/// Plays the interface sounds the movies and panels asked for.
#[allow(clippy::too_many_arguments)]
pub(crate) fn play_ui_sounds(
    mut commands: Commands,
    mut sounds: ResMut<UiSounds>,
    banks: Option<Res<SfxBanks>>,
    install: Option<Res<viewer::SharedInstall>>,
    mut audio: ResMut<Assets<AudioSource>>,
    playing: Query<(), With<UiSound>>,
) {
    let now = Instant::now();
    let volume = viewer::tune::Music::current().interface_volume.clamp(0.0, 2.0);
    let mut count = playing.iter().count();

    // Finished decodes become audio sources and, if someone is waiting,
    // play.
    finish_decodes(&mut sounds, &mut audio, &mut commands, volume, now, &mut count);

    // Requests: the banks and the install must be there to answer them.
    let (Some(banks), Some(install)) = (banks, install) else {
        if let Ok(mut inbox) = INBOX.lock() {
            inbox.retain(|(_, at)| !expired(*at, now));
        }
        return;
    };
    if !sounds.prewarmed {
        sounds.prewarmed = true;
        for name in PREWARM {
            start_decode(&mut sounds, &banks, &install, name, None);
        }
    }
    let requests = match INBOX.lock() {
        Ok(mut inbox) => std::mem::take(&mut *inbox),
        Err(_) => return,
    };
    for (name, at) in requests {
        if expired(at, now) {
            continue;
        }
        let key = name.to_ascii_lowercase();
        if throttled(sounds.last_played.get(&key).copied(), now) {
            continue;
        }
        if count >= MOST_UI_SOUNDS {
            continue;
        }
        if let Some(layers) = sounds.by_event.get(&key) {
            let layers = layers.clone();
            let n = play_layers(&mut commands, &layers, volume);
            if n > 0 {
                count += n;
                sounds.last_played.insert(key, now);
            }
            continue;
        }
        if let Some((_, play_at)) = sounds.pending.get_mut(&key) {
            *play_at = Some(at);
            continue;
        }
        start_decode(&mut sounds, &banks, &install, &key, Some(at));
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
    count: &mut usize,
) {
    let keys: Vec<String> = sounds.pending.keys().cloned().collect();
    for key in keys {
        let Some((task, _)) = sounds.pending.get_mut(&key) else {
            continue;
        };
        let Some(decoded) = bevy::tasks::block_on(bevy::tasks::poll_once(task)) else {
            continue;
        };
        let (_, play_at) = sounds.pending.remove(&key).expect("pending entry");
        let layers: Vec<Vec<Handle<AudioSource>>> = decoded
            .into_iter()
            .map(|choices| {
                choices
                    .into_iter()
                    .map(|ogg| audio.add(AudioSource { bytes: ogg.into() }))
                    .collect()
            })
            .collect();
        if logging() {
            eprintln!("ui sound {key}: {} layer(s) decoded", layers.len());
        }
        if let Some(at) = play_at
            && !expired(at, now)
            && !throttled(sounds.last_played.get(&key).copied(), now)
            && *count < MOST_UI_SOUNDS
        {
            let n = play_layers(commands, &layers, volume);
            if n > 0 {
                *count += n;
                sounds.last_played.insert(key.clone(), now);
            }
        }
        sounds.by_event.insert(key, layers);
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
        let layers: Vec<Vec<SoundRef>> = vec![
            (0..9).map(sref).collect(),
            vec![],
            vec![sref(20)],
            vec![sref(30)],
            vec![sref(40)],
            vec![sref(50)],
        ];
        let plan = decode_plan(&layers);
        assert_eq!(plan.len(), MOST_LAYERS);
        assert_eq!(plan[0].len(), MOST_CHOICES);
        assert_eq!(plan[1], vec![sref(20)]);
    }

    #[test]
    fn blank_requests_are_ignored() {
        INBOX.lock().unwrap().clear();
        request("   ");
        request("");
        assert!(INBOX.lock().unwrap().is_empty());
        request(" play_gui_interface_error ");
        let inbox = INBOX.lock().unwrap();
        assert_eq!(inbox.len(), 1);
        assert_eq!(inbox[0].0, "play_gui_interface_error");
    }
}
