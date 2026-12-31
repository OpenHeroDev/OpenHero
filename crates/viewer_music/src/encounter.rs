//! The music of the player's fight.
//!
//! An encounter can name an intro cue, a main cue and a success cue. The main
//! cue starts three seconds after the intro. When the fight is won, the success
//! cue plays if the encounter also names a main cue. An encounter with a main
//! cue and no success cue goes silent instead. After either, the area stays
//! silent for a moment, and then its own music starts again. A fight whose
//! encounter names no cue does not touch the area's music.

use std::collections::{HashMap, HashSet};

use swtor_world::music::{
    EncounterCue, EncounterMusicSpec, EventSound, PlaylistCursor, PlaylistMemory, TrackSource,
};

use crate::sfx::fastrand_index;

/// How long after the intro cue the main cue starts, in seconds.
const INTRO_SECONDS: f32 = 3.0;
/// How long the silence that ends a fight lasts, in seconds.
const SILENCE_SECONDS: f32 = 1.0;
/// How long nobody has to fight before the fight counts as over, in seconds.
const FIGHT_OVER_SECONDS: f32 = 1.5;

/// The part of a fight that chose the music.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum EncounterMusicPhase {
    /// No fight has music.
    #[default]
    Ambient,
    CombatIntro,
    CombatMain,
    /// The fight is over and its last music or silence is not.
    CombatSuccess,
}

/// A foe in the area that belongs to an encounter.
pub struct Foe<'a> {
    pub id: u32,
    pub encounter: &'a str,
    pub alive: bool,
    pub fighting: bool,
    /// It has all its health.
    pub unhurt: bool,
}

pub struct Player {
    pub in_combat: bool,
    pub alive: bool,
}

struct Fight {
    encounter: String,
    main: Option<EncounterCue>,
    success: Option<EncounterCue>,
    /// Whether the encounter names these cues, even if they have no music.
    names_main: bool,
    names_success: bool,
    /// Seconds until the main cue starts.
    intro_left: Option<f32>,
    /// The foes that have fought.
    fought: Vec<u32>,
    /// One of them has died.
    killed: bool,
    /// Seconds since anyone fought.
    over_for: f32,
}

/// Chooses the music of the player's fight and says when to play it.
#[derive(Default)]
pub struct EncounterMusic {
    phase: EncounterMusicPhase,
    fight: Option<Fight>,
    /// The fight's music, or its silence, has taken the area music's place.
    holds: bool,
    /// The priority of the cue that plays. A lower one does not replace it.
    priority: i64,
    cue: String,
    event: String,
    cursor: Option<PlaylistCursor>,
    memory: PlaylistMemory,
    current: Option<TrackSource>,
    /// The track to start.
    wanted: Option<TrackSource>,
    /// Seconds until the cue's play time is over.
    play_left: Option<f32>,
    /// Seconds until the area's music starts again.
    return_left: Option<f32>,
    zone_return: f32,
    /// The music ends with the track that plays.
    last_track: bool,
    silence: bool,
    area_return: bool,
    new_music: bool,
    /// Tracks that could not be read.
    unreadable: HashSet<u32>,
}

impl EncounterMusic {
    pub fn phase(&self) -> EncounterMusicPhase {
        self.phase
    }

    /// Whether the area's music has to wait.
    pub fn holds_music(&self) -> bool {
        self.holds
    }

    /// Leaves the fight and its music at once, as for a change of area.
    pub fn forget(&mut self) {
        *self = EncounterMusic {
            memory: std::mem::take(&mut self.memory),
            unreadable: std::mem::take(&mut self.unreadable),
            ..Default::default()
        };
    }

    /// Moves the timers on. `zone_return_ms` is the area's own delay before
    /// its music starts again.
    pub fn step(&mut self, dt: f32, zone_return_ms: u32) {
        fn over(left: &mut Option<f32>, dt: f32) -> bool {
            let Some(seconds) = left else {
                return false;
            };
            *seconds -= dt;
            let over = *seconds <= 0.0;
            if over {
                *left = None;
            }
            over
        }
        self.zone_return = zone_return_ms as f32 / 1000.0;
        if over(&mut self.return_left, dt) {
            self.release();
            self.area_return = true;
        }
        if over(&mut self.play_left, dt) {
            self.close();
        }
        if let Some(fight) = self.fight.as_mut()
            && over(&mut fight.intro_left, dt)
        {
            self.start_main();
        }
    }

    /// Follows the area's foes. Starts the music of a fight whose encounter
    /// has any, and ends it when the fight is over. `find` looks a cue up.
    pub fn watch<'a>(
        &mut self,
        dt: f32,
        player: Player,
        foes: impl Iterator<Item = Foe<'a>>,
        catalog: &HashMap<String, EncounterMusicSpec>,
        find: impl Fn(&str) -> Option<EncounterCue>,
    ) {
        let mut engaged: Option<(&str, &EncounterMusicSpec)> = None;
        let (mut fighting, mut unhurt, mut hurt) = (false, false, false);
        for foe in foes {
            if let Some(fight) = self.fight.as_mut()
                && fight.encounter == foe.encounter
            {
                if foe.alive && foe.fighting {
                    fighting = true;
                    if !fight.fought.contains(&foe.id) {
                        fight.fought.push(foe.id);
                    }
                }
                if fight.fought.contains(&foe.id) {
                    fight.killed |= !foe.alive;
                    unhurt |= foe.alive && foe.unhurt;
                    hurt |= foe.alive && !foe.unhurt;
                }
            } else if engaged.is_none() && foe.alive && foe.fighting {
                engaged = catalog
                    .get(foe.encounter)
                    .filter(|spec| spec.has_combat_music())
                    .map(|spec| (foe.encounter, spec));
            }
        }
        if let Some(fight) = self.fight.as_mut() {
            if fighting && player.in_combat {
                fight.over_for = 0.0;
                return;
            }
            fight.over_for += dt;
            if fight.over_for < FIGHT_OVER_SECONDS {
                return;
            }
            // A foe that is back at full health has given up the fight, and one
            // that stopped while hurt has surrendered.
            let won = player.alive && !unhurt && (fight.killed || hurt);
            self.finish(won);
        }
        if player.in_combat
            && let Some((encounter, spec)) = engaged
        {
            self.start(encounter, spec, find);
        }
    }

    fn start(
        &mut self,
        encounter: &str,
        spec: &EncounterMusicSpec,
        find: impl Fn(&str) -> Option<EncounterCue>,
    ) {
        let intro = EncounterMusicSpec::named(&spec.intro);
        let main = EncounterMusicSpec::named(&spec.main);
        let success = EncounterMusicSpec::named(&spec.success);
        self.fight = Some(Fight {
            encounter: encounter.to_string(),
            main: main.and_then(&find),
            success: success.and_then(&find),
            names_main: main.is_some(),
            names_success: success.is_some(),
            intro_left: intro.is_some().then_some(INTRO_SECONDS),
            fought: Vec::new(),
            killed: false,
            over_for: 0.0,
        });
        if let Some(intro) = intro {
            self.phase = EncounterMusicPhase::CombatIntro;
            if let Some(cue) = find(intro) {
                self.play(&cue);
            }
        } else {
            self.start_main();
        }
    }

    fn start_main(&mut self) {
        self.phase = EncounterMusicPhase::CombatMain;
        if let Some(cue) = self.fight.as_ref().and_then(|fight| fight.main.clone()) {
            self.play(&cue);
        }
    }

    fn finish(&mut self, won: bool) {
        let Some(fight) = self.fight.take() else {
            return;
        };
        self.phase = EncounterMusicPhase::CombatSuccess;
        if !won || (fight.names_main && !fight.names_success) {
            self.end_in_silence();
        } else if fight.names_main {
            let played = fight.success.as_ref().is_some_and(|cue| self.play(cue));
            // The client leaves a cue without a play time on until something
            // replaces it. Here the area's music returns after its track.
            if !played || self.play_left.is_none() {
                self.end_after_track();
            }
        } else if self.play_left.is_none() {
            // Only an intro was named, and its play time ends it.
            self.end_after_track();
        }
        if !self.holds {
            self.phase = EncounterMusicPhase::Ambient;
        }
    }

    /// Plays a cue in place of the one before. Returns whether it did.
    fn play(&mut self, cue: &EncounterCue) -> bool {
        if cue.event.priority < self.priority {
            return false;
        }
        match &cue.sound {
            EventSound::Unchanged => return false,
            EventSound::Silent => {
                // Without music of its own, a fight does not silence the area.
                if !self.holds {
                    return false;
                }
                self.fall_silent();
            }
            EventSound::Playlist(playlist) => {
                // The event that plays already does not start again.
                if self.cursor.is_none() || self.event != cue.event.event {
                    self.cursor = Some(PlaylistCursor::new(playlist.clone()));
                    self.holds = true;
                    self.silence = false;
                    self.next_track();
                }
                self.new_music = true;
            }
        }
        self.cue.clone_from(&cue.cue);
        self.event.clone_from(&cue.event.event);
        self.priority = cue.event.priority;
        self.last_track = false;
        self.return_left = None;
        self.play_left = cue.event.play_ms.map(|ms| ms as f32 / 1000.0);
        true
    }

    fn next_track(&mut self) {
        /// Unreadable tracks passed over before the cue counts as over.
        const MOST_SKIPS: usize = 64;
        self.wanted = None;
        if let Some(cursor) = self.cursor.as_mut() {
            self.wanted = (0..MOST_SKIPS)
                .map_while(|_| cursor.next_track(&mut self.memory, &mut fastrand_index))
                .find(|track| !self.unreadable.contains(&track.source_id));
        }
        self.current = self.wanted;
        if self.wanted.is_none() {
            self.cursor = None;
        }
    }

    fn fall_silent(&mut self) {
        self.cursor = None;
        self.current = None;
        self.wanted = None;
        self.silence = true;
    }

    /// The silence that ends a fight's music.
    fn end_in_silence(&mut self) {
        if self.holds {
            self.fall_silent();
            self.last_track = false;
            self.return_left = None;
            self.play_left = Some(SILENCE_SECONDS);
        }
    }

    fn end_after_track(&mut self) {
        if self.current.is_some() {
            self.last_track = true;
        } else {
            self.end_in_silence();
        }
    }

    /// Ends the cue. The area's music starts again after its delay.
    fn close(&mut self) {
        self.fall_silent();
        self.priority = 0;
        self.last_track = false;
        self.play_left = None;
        self.return_left = Some(self.zone_return);
    }

    /// Gives the music back to the area.
    fn release(&mut self) {
        self.holds = false;
        self.priority = 0;
        self.cursor = None;
        self.current = None;
        self.wanted = None;
        self.last_track = false;
        self.play_left = None;
        self.return_left = None;
        if self.fight.is_none() {
            self.phase = EncounterMusicPhase::Ambient;
        }
    }

    /// The track that played has ended.
    pub fn track_finished(&mut self) {
        if self.last_track {
            self.close();
            return;
        }
        self.next_track();
        // A cue that is over during the fight leaves silence behind it.
        if self.wanted.is_none() && self.fight.is_none() && self.play_left.is_none() {
            self.close();
        }
    }

    /// Another cue plays over the fight's music. The main cue starts again
    /// after it if the fight goes on.
    pub fn interrupted(&mut self) {
        self.silence = false;
        if !self.holds {
            return;
        }
        self.play_left = None;
        self.return_left = None;
        if self.fight.is_some() && self.current.is_some() {
            self.wanted = self.current;
        } else {
            self.release();
        }
    }

    /// A track cannot be read, so the cue moves on to another.
    pub fn skip_unreadable(&mut self, source_id: u32) {
        self.unreadable.insert(source_id);
        if self
            .wanted
            .is_some_and(|track| track.source_id == source_id)
        {
            self.track_finished();
        }
    }

    /// The cue and the track that should start now.
    pub fn wanted_track(&self) -> Option<(&str, TrackSource)> {
        self.wanted.map(|track| (self.cue.as_str(), track))
    }

    pub fn track_started(&mut self) {
        self.wanted = None;
    }

    /// Whether what plays should fade to silence now.
    pub fn take_silence(&mut self) -> bool {
        std::mem::take(&mut self.silence)
    }

    /// Whether the area's music should start again now.
    pub fn take_area_return(&mut self) -> bool {
        std::mem::take(&mut self.area_return)
    }

    /// Whether the fight has started a cue since the last call.
    pub fn take_new_music(&mut self) -> bool {
        std::mem::take(&mut self.new_music)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use swtor_world::music::{CuePlaylist, MusicEvent};

    const ZONE_RETURN_MS: u32 = 5_000;

    fn track(source_id: u32) -> TrackSource {
        TrackSource {
            stream_type: 1,
            source_id,
        }
    }

    /// The cues the tests know, as the table and the bank would give them.
    fn find(cue: &str) -> Option<EncounterCue> {
        let list = |tracks: &[u32]| {
            let tracks: Vec<TrackSource> = tracks.iter().map(|&id| track(id)).collect();
            EventSound::Playlist(CuePlaylist::looping(&tracks))
        };
        let (sound, play_ms, priority) = match cue {
            "intro" => (list(&[1]), Some(5_000), 6),
            "main" => (list(&[2, 3]), None, 6),
            "short main" => (list(&[2]), Some(20_000), 6),
            "success" => (list(&[4]), Some(12_000), 6),
            "endless success" => (list(&[5]), None, 6),
            "low success" => (list(&[6]), None, 5),
            "silence" => (EventSound::Silent, Some(1_000), 6),
            "no event" => (EventSound::Unchanged, None, 6),
            _ => return None,
        };
        Some(EncounterCue {
            cue: cue.into(),
            event: MusicEvent {
                event: format!("play {cue}"),
                play_ms,
                priority,
            },
            sound,
        })
    }

    fn spec(intro: &str, main: &str, success: &str) -> EncounterMusicSpec {
        let cue = |name: &str| Some(name.to_string()).filter(|name| !name.is_empty());
        EncounterMusicSpec {
            intro: cue(intro),
            main: cue(main),
            success: cue(success),
        }
    }

    #[derive(Clone, Copy, PartialEq)]
    enum Boss {
        Fighting,
        Dead,
        Reset,
        Surrendered,
        Gone,
    }

    /// A fight with one boss, and what the area's music and the speaker do.
    struct Scene {
        music: EncounterMusic,
        catalog: HashMap<String, EncounterMusicSpec>,
        boss: Boss,
        player_alive: bool,
        /// The track that plays. The area's own is 100.
        heard: Option<u32>,
        area_starts: usize,
    }

    impl Scene {
        fn new(spec: EncounterMusicSpec) -> Self {
            Scene {
                music: EncounterMusic::default(),
                catalog: [("enc.boss".to_string(), spec)].into(),
                boss: Boss::Fighting,
                player_alive: true,
                heard: Some(100),
                area_starts: 0,
            }
        }

        fn run(&mut self, seconds: f32) {
            const DT: f32 = 0.05;
            for _ in 0..(seconds / DT).round() as usize {
                self.music.step(DT, ZONE_RETURN_MS);
                let fighting = self.boss == Boss::Fighting;
                let foe = (self.boss != Boss::Gone).then_some(Foe {
                    id: 7,
                    encounter: "enc.boss",
                    alive: self.boss != Boss::Dead,
                    fighting,
                    unhurt: self.boss == Boss::Reset,
                });
                let player = Player {
                    in_combat: fighting && self.player_alive,
                    alive: self.player_alive,
                };
                self.music
                    .watch(DT, player, foe.into_iter(), &self.catalog, find);
                if self.music.take_silence() {
                    self.heard = None;
                }
                if self.music.take_area_return() {
                    self.heard = Some(100);
                    self.area_starts += 1;
                }
                if let Some((_, track)) = self.music.wanted_track() {
                    self.heard = Some(track.source_id);
                    self.music.track_started();
                }
            }
        }

        /// The boss is out of the fight for as long as it takes to count.
        fn end(&mut self, boss: Boss) {
            self.boss = boss;
            self.run(FIGHT_OVER_SECONDS + 0.1);
        }
    }

    #[test]
    fn a_fight_without_a_cue_leaves_the_areas_music_alone() {
        for spec in [
            spec("", "", ""),
            spec("", " ", "success"),
            spec("", "unknown", ""),
            spec("", "no event", "silence"),
        ] {
            let mut scene = Scene::new(spec);
            scene.run(30.0);
            assert_eq!(scene.heard, Some(100));
            assert!(!scene.music.holds_music());
            scene.end(Boss::Dead);
            scene.run(30.0);
            assert_eq!(scene.heard, Some(100));
            assert_eq!(scene.area_starts, 0, "it is not started again either");
            assert_eq!(scene.music.phase(), EncounterMusicPhase::Ambient);
        }
    }

    #[test]
    fn the_main_cue_starts_three_seconds_after_the_intro() {
        let mut scene = Scene::new(spec("intro", "main", "success"));
        scene.run(2.8);
        assert_eq!(scene.heard, Some(1));
        assert_eq!(scene.music.phase(), EncounterMusicPhase::CombatIntro);
        scene.run(0.4);
        assert_eq!(scene.heard, Some(2));
        assert_eq!(scene.music.phase(), EncounterMusicPhase::CombatMain);
        // The intro's own play time does not end the main cue.
        scene.run(60.0);
        assert_eq!(scene.heard, Some(2));
        scene.music.track_finished();
        scene.run(0.1);
        assert_eq!(scene.heard, Some(3));
    }

    #[test]
    fn a_won_fight_plays_its_success_cue_and_then_the_areas_music() {
        let mut scene = Scene::new(spec("", "main", "success"));
        scene.run(10.0);
        scene.end(Boss::Dead);
        assert_eq!(scene.heard, Some(4));
        scene.run(12.0);
        assert_eq!(scene.heard, None, "the area waits for its delay");
        scene.run(5.2);
        assert_eq!((scene.heard, scene.area_starts), (Some(100), 1));
        assert!(!scene.music.holds_music());
    }

    #[test]
    fn a_fight_without_a_success_cue_ends_in_silence() {
        for (success, boss) in [
            ("", Boss::Dead),
            ("silence", Boss::Dead),
            ("success", Boss::Reset),
            ("success", Boss::Gone),
        ] {
            let mut scene = Scene::new(spec("", "main", success));
            scene.run(10.0);
            scene.end(boss);
            assert_eq!(scene.heard, None);
            scene.run(6.3);
            assert_eq!((scene.heard, scene.area_starts), (Some(100), 1));
        }

        let mut scene = Scene::new(spec("", "main", "success"));
        scene.run(10.0);
        scene.player_alive = false;
        scene.run(FIGHT_OVER_SECONDS + 0.1);
        assert_eq!(scene.heard, None, "a lost fight has no success cue");
    }

    #[test]
    fn a_foe_that_surrenders_is_beaten() {
        let mut scene = Scene::new(spec("", "main", "success"));
        scene.run(10.0);
        scene.end(Boss::Surrendered);
        assert_eq!(scene.heard, Some(4));
    }

    #[test]
    fn a_success_cue_without_a_play_time_ends_with_its_track() {
        // A cue of a lower priority, or one the table lacks, leaves the main
        // cue on.
        for (success, heard) in [
            ("endless success", 5),
            ("low success", 2),
            ("no music change", 2),
        ] {
            let mut scene = Scene::new(spec("", "main", success));
            scene.run(10.0);
            scene.end(Boss::Dead);
            scene.run(30.0);
            assert_eq!(scene.heard, Some(heard), "{success}");
            scene.music.track_finished();
            scene.run(5.2);
            assert_eq!((scene.heard, scene.area_starts), (Some(100), 1));
        }
    }

    #[test]
    fn a_main_cue_with_a_play_time_gives_way_to_the_area_during_the_fight() {
        let mut scene = Scene::new(spec("", "short main", ""));
        scene.run(19.0);
        assert_eq!(scene.heard, Some(2));
        scene.run(7.0);
        assert_eq!(scene.heard, Some(100));
        scene.end(Boss::Dead);
        scene.run(10.0);
        assert_eq!(scene.area_starts, 1, "the end of the fight changes nothing");
    }

    #[test]
    fn a_moment_out_of_combat_keeps_the_music() {
        let mut scene = Scene::new(spec("intro", "main", "success"));
        scene.run(10.0);
        scene.boss = Boss::Surrendered;
        scene.run(1.0);
        scene.boss = Boss::Fighting;
        scene.run(5.0);
        assert_eq!(scene.heard, Some(2));
        assert_eq!(scene.music.phase(), EncounterMusicPhase::CombatMain);
    }

    #[test]
    fn a_cue_played_over_a_fight_gives_the_main_cue_back() {
        let mut scene = Scene::new(spec("", "main", ""));
        scene.run(10.0);
        scene.music.interrupted();
        assert!(scene.music.holds_music(), "the area's music still waits");
        scene.heard = None;
        scene.run(0.1);
        assert_eq!(scene.heard, Some(2));
    }

    #[test]
    fn a_track_that_cannot_be_read_is_passed_over() {
        let mut music = EncounterMusic::default();
        music.start("enc.boss", &spec("", "main", ""), find);
        music.skip_unreadable(2);
        assert_eq!(music.wanted_track().map(|(_, t)| t.source_id), Some(3));
        music.skip_unreadable(3);
        assert!(music.wanted_track().is_none(), "nothing is left to try");
    }

    #[test]
    fn a_change_of_area_forgets_the_fight() {
        let mut scene = Scene::new(spec("", "main", "success"));
        scene.run(10.0);
        scene.music.forget();
        scene.boss = Boss::Gone;
        scene.heard = Some(100);
        scene.run(30.0);
        assert_eq!((scene.heard, scene.area_starts), (Some(100), 0));
    }
}
