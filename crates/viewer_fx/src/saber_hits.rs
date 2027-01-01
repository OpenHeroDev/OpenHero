//! Makes sure that a lightsaber that hits somebody is heard.
//!
//! The sound of a hit is SWTOR's own, from the effects of the ability's
//! scripts, and is left as it is. Two contacts have none: a blade that passes
//! through a body no hit landed on, which [`crate::body_marks`] cuts all the
//! same, and a hit whose scripts start no hit sound. Those get a sound of
//! OpenHero's choice, one of SWTOR's own lightsaber hits.
//!
//! - A contact waits [`GRACE`] for a sound of the game's own on the body.
//! - What is a hit sound is told from the name of its event (inferred).

use bevy::prelude::*;
use play::EntityId;
use swtor_combat_data::combat_audio::{SABER_CONTACT, SABER_CONTACT_GAIN};
use viewer_bodies::driven::{CombatSoundEvent, CombatSoundQueue, Driven, HIT_DELAY};
use viewer_bodies::fx::{AttenuatedSoundEvent, FxId, FxSoundQueue};

use crate::body_marks::{SETTLE, lands_in};

/// How long a contact waits for the game's own sound, in seconds.
const GRACE: f32 = 0.1;
/// How long before a contact the game's own sound still counts for it, and
/// the least time between two sounds of one attacker on one body.
const BEFORE: f32 = 0.25;
/// How near a body a sound is that belongs to it, in metres.
const NEAR: f32 = 1.5;
/// The same for a sound of the attacker's own effect. Such an effect plays on the
/// skin that the weapon touched, which is far from the chest of a large droid.
const NEAR_OWN: f32 = 4.0;
/// How high over its feet a body is hit, in metres.
const CHEST: f32 = 1.1;
/// The most contacts that wait at once.
const MOST: usize = 32;

/// A blade meeting a body.
struct Contact {
    by: EntityId,
    on: EntityId,
    /// When it was first looked at, and when it lands.
    asked: Option<f32>,
    lands: f32,
    /// The blade is in the body already.
    now: bool,
}

/// The contacts that wait to be heard, and the hit sounds of late.
#[derive(Resource, Default)]
pub struct SaberHits {
    waiting: Vec<Contact>,
    /// The game's own hit sounds: whose body, where and when.
    heard: Vec<(Option<EntityId>, Vec3, f32)>,
    /// The sounds made here: attacker, body and when.
    made: Vec<(EntityId, EntityId, f32)>,
}

impl SaberHits {
    /// A hit of `by`'s lightsaber on `on`, whose blow is still to land.
    pub(crate) fn strike(&mut self, by: EntityId, on: EntityId) {
        self.add(by, on, false);
    }

    /// `by`'s blade is passing through `on`.
    pub(crate) fn pass(&mut self, by: EntityId, on: EntityId) {
        self.add(by, on, true);
    }

    fn add(&mut self, by: EntityId, on: EntityId, now: bool) {
        let known = |c: &Contact| c.by == by && c.on == on;
        if by != on && self.waiting.len() < MOST && !self.waiting.iter().any(known) {
            self.waiting.push(Contact {
                by,
                on,
                asked: None,
                lands: 0.0,
                now,
            });
        }
    }
}

/// Whether an effect's sound is that of a hit, by the name of its event.
fn is_hit_sound(sound: &AttenuatedSoundEvent) -> bool {
    let name = sound.start_event.to_ascii_lowercase();
    ["damage", "impact", "hit", "crit"]
        .iter()
        .any(|word| name.contains(word))
}

/// Plays the sound of every contact that the game gave none. It runs after
/// the effects have started their sounds and before the mixer takes them.
pub fn sound_hits(
    time: Res<Time>,
    mut hits: ResMut<SaberHits>,
    effects: Res<FxSoundQueue>,
    mut sounds: ResMut<CombatSoundQueue>,
    bodies: Query<(&FxId, &GlobalTransform, Option<&Driven>)>,
) {
    let now = time.elapsed_secs();
    let hits = &mut *hits;
    hits.heard.retain(|(.., at)| now - at <= BEFORE + GRACE);
    hits.made.retain(|(.., at)| now - at < BEFORE);
    for sound in effects.0.iter().filter(|s| is_hit_sound(s)) {
        let at = sound.world_pos.unwrap_or(Vec3::MAX);
        hits.heard.push((sound.source_entity, at, now));
    }
    let find = |id| bodies.iter().find(|(own, ..)| own.0 == id);
    let (heard, made) = (&hits.heard, &mut hits.made);
    hits.waiting.retain_mut(|c| {
        let (Some(by), Some(on)) = (find(c.by), find(c.on)) else {
            return false;
        };
        let asked = *c.asked.get_or_insert(now);
        if c.now {
            c.lands = asked;
        } else if now - asked <= SETTLE {
            // The attacker's body may not have started its clip yet.
            c.lands = lands_in(by.2).map_or(asked + HIT_DELAY, |wait| now + wait);
        }
        if now < c.lands + GRACE {
            return true;
        }
        let chest = on.1.translation() + Vec3::Y * CHEST;
        let own = heard.iter().any(|(whose, at, when)| {
            let near = if *whose == Some(c.by) { NEAR_OWN } else { NEAR };
            *when >= c.lands - BEFORE && (*whose == Some(c.on) || at.distance(chest) < near)
        });
        if !own && !made.iter().any(|(by, on, _)| *by == c.by && *on == c.on) {
            made.push((c.by, c.on, now));
            sounds.0.extend(
                SABER_CONTACT
                    .iter()
                    .map(|layer| CombatSoundEvent::one_shot(layer, chest, SABER_CONTACT_GAIN)),
            );
        }
        false
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    const BY: EntityId = EntityId(1);
    const ON: EntityId = EntityId(2);

    fn app() -> App {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
                std::time::Duration::from_millis(16),
            ))
            .init_resource::<SaberHits>()
            .init_resource::<FxSoundQueue>()
            .init_resource::<CombatSoundQueue>()
            .add_systems(Update, sound_hits);
        for (id, x) in [(BY, 0.0), (ON, 3.0)] {
            app.world_mut()
                .spawn((FxId(id), GlobalTransform::from_xyz(x, 0.0, 0.0)));
        }
        app
    }

    /// Runs `secs` and tells how many contacts were sounded in it.
    fn run(app: &mut App, secs: f32) -> usize {
        for _ in 0..(secs / 0.016).ceil() as usize {
            app.update();
            app.world_mut().resource_mut::<FxSoundQueue>().0.clear();
        }
        let mut queue = app.world_mut().resource_mut::<CombatSoundQueue>();
        std::mem::take(&mut queue.0).len() / SABER_CONTACT.len()
    }

    fn effect_sound(app: &mut App, name: &str, whose: EntityId, x: f32) {
        let sound = AttenuatedSoundEvent {
            start_event: name.into(),
            world_pos: Some(Vec3::new(x, 1.0, 0.0)),
            source_entity: Some(whose),
            ..AttenuatedSoundEvent::stop_only(String::new(), 0.0)
        };
        app.world_mut().resource_mut::<FxSoundQueue>().0.push(sound);
    }

    #[test]
    fn a_contact_with_no_sound_of_its_own_gets_one() {
        let mut app = app();
        app.world_mut().resource_mut::<SaberHits>().pass(BY, ON);
        assert_eq!(run(&mut app, 1.0), 1);
        app.world_mut().resource_mut::<SaberHits>().strike(BY, ON);
        assert_eq!(run(&mut app, HIT_DELAY + 1.0), 1);
    }

    #[test]
    fn the_game_s_own_hit_sound_is_not_doubled() {
        let mut app = app();
        // On the body, and from the attacker's effect but at the body.
        for whose in [ON, BY] {
            app.world_mut().resource_mut::<SaberHits>().pass(BY, ON);
            app.update();
            effect_sound(&mut app, "Play_damage_lightsaber_clash", whose, 3.0);
            assert_eq!(run(&mut app, 1.0), 0);
        }
        // A hit on somebody else, and a swing, are not this body's hit.
        for (name, x) in [
            ("Play_damage_lightsaber_clash", 9.0),
            ("play_weapon_melee_righthand_swing_normal", 3.0),
        ] {
            app.world_mut().resource_mut::<SaberHits>().pass(BY, ON);
            effect_sound(&mut app, name, BY, x);
            assert_eq!(run(&mut app, 1.0), 1, "{name}");
        }
    }

    #[test]
    fn one_contact_sounds_once() {
        let mut app = app();
        for _ in 0..3 {
            app.world_mut().resource_mut::<SaberHits>().pass(BY, ON);
            app.update();
        }
        assert_eq!(run(&mut app, 1.0), 1);
    }
}
