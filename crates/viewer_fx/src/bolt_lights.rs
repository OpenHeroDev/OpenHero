//! The light that blaster bolts throw on what they pass.
//!
//! This is OpenHero's own addition behind the Blaster Bolt Lights option, which
//! is off by default. The effects of SWTOR's bolts carry no light: the light
//! list is empty in the files of the standard bolt, its trail and three of
//! the trooper's special bolts. Only the flash at the muzzle has one.
//!
//! Two kinds of bolt get a light. One is OpenHero's plain bolt
//! ([`crate::blaster`]). The other is a projectile effect of SWTOR that a gun
//! fires, which draws the bolts of nearly every blaster attack.
//!
//! The lights share one limit with the lights of all other effects.
//! [`crate::fx::step_fx`] chooses its own lights first and writes into
//! [`EffectLightBudget`] how many shine. [`light_bolts`] runs after it in the
//! same frame and takes only the places that are left.
//!
//! The list of lights that the shaders read is made in `Update`, from what the
//! last frame's `PostUpdate` wrote. A light that stood at its bolt would
//! therefore shine a frame behind it. [`light_bolts`] puts each light where its
//! bolt is drawn in the next frame, and puts it out when its bolt will be gone.

use std::collections::HashSet;

use bevy::prelude::*;
use viewer::Game;
use viewer::swtor_lights::{SWTOR_LIGHT_TYPE_OMNI, SwtorLocalLightSource};

use crate::blaster::BlasterBatchSystem;
use crate::bolt_hits::fires_gun;
use crate::fx::{FxInstance, holds_gun, view_camera};
use crate::projectile_oracle::{ProjectileOracle, ProjectileTransactionId};

/// How far the light of a bolt reaches, in metres. A bolt flies about 1.3 m
/// above the ground, so it lights a patch of ground and any wall it passes.
const REACH: f32 = 3.5;

/// The intensity of the light, on the scale of `_fxIntensity`. SWTOR's muzzle
/// flash has 1 to 3 with a range of 1 m. This light reaches farther and moves
/// through the whole view, so it is weaker. The shots of a fast burst are about
/// 4 m apart, so seldom more than two lights add up at one place.
const INTENSITY: f32 = 0.6;

/// How long the light takes to go out where its bolt ended, in seconds.
const FADE: f32 = 0.1;

/// How many effect lights may shine, and how many places the lights of the
/// effects have taken in this frame.
#[derive(Resource, Debug, Default)]
pub struct EffectLightBudget {
    /// The most effect lights that shine at once, bolts included.
    pub limit: usize,
    /// How many lights of lightsabers, abilities and other effects shine.
    pub lit: usize,
    /// Whether the higher limit holds in a program that has no Graphics page.
    pub more_without_game: bool,
}

impl EffectLightBudget {
    /// How many bolts can have a light.
    pub fn free(&self) -> usize {
        self.limit.saturating_sub(self.lit)
    }
}

/// A bolt that an effect of SWTOR draws, as [`FxInstance::flying_bolt`] tells it.
pub(crate) struct EffectBolt {
    pub(crate) flight: ProjectileTransactionId,
    /// The object that flies. Its [`Transform`] already holds the place where
    /// the effect is drawn in the next frame.
    pub(crate) carrier: Entity,
    pub(crate) colour: Vec3,
}

/// Marks an entity that is the light of a bolt.
#[derive(Component)]
pub struct BoltLight;

/// Tells the bolts apart from one frame to the next.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum BoltKey {
    /// A plain bolt, by its own number.
    Plain(u64),
    /// The projectiles of one shot, such as a bolt and its trail.
    Shot(u64),
    /// A projectile that is a shot of its own.
    Flight(u64),
}

/// The light of one bolt.
#[derive(Debug, Clone, Copy)]
struct Glow {
    key: BoltKey,
    /// Where the bolt is in the next frame, or was last.
    at: Vec3,
    /// The colour of the bolt. Its strongest channel is 1.
    colour: Vec3,
    /// How long ago the bolt ended, in seconds. 0 while it flies.
    ended: f32,
}

impl Glow {
    fn new(key: BoltKey, at: Vec3, colour: Vec3) -> Option<Self> {
        let peak = colour.max_element();
        (peak > 1e-3 && at.is_finite()).then(|| Self {
            key,
            at,
            colour: colour.max(Vec3::ZERO) / peak,
            ended: 0.0,
        })
    }

    fn intensity(&self) -> f32 {
        INTENSITY * (1.0 - self.ended / FADE).clamp(0.0, 1.0)
    }
}

/// The lights of the bolts. The same few entities serve every shot.
#[derive(Resource, Default)]
pub struct BoltLights {
    /// Whether bolts have lights in a program that has no Graphics page.
    pub without_game: bool,
    /// The light entities. The first ones shine, in the order of `lit`.
    pool: Vec<Entity>,
    /// The lights that shone in the last frame.
    lit: Vec<Glow>,
    /// The bolts of an area the player has left. They stay dark.
    left: HashSet<BoltKey>,
}

impl BoltLights {
    /// How many bolt lights shine now.
    pub fn shining(&self) -> usize {
        self.lit.len()
    }
}

/// A light of this colour and intensity that lights the ground, objects,
/// characters, plants and water. It casts no shadow.
pub(crate) fn source(colour: Vec3, intensity: f32) -> SwtorLocalLightSource {
    let (dir, proj_right, proj_up) = SwtorLocalLightSource::projection_basis(Quat::IDENTITY);
    let (characters, specular, bump, reflect) = (true, true, true, false);
    let (heightmaps, granny, speed_tree, water) = (true, true, true, true);
    SwtorLocalLightSource {
        light_type: SWTOR_LIGHT_TYPE_OMNI,
        color: colour.to_array(),
        intensity,
        range: REACH,
        half_extents: Vec3::splat(REACH),
        inv_rear_falloff: 1.0,
        dir,
        proj_right,
        proj_up,
        inner_angle: 0.0,
        outer_angle: std::f32::consts::FRAC_PI_4,
        shadow_angle: std::f32::consts::FRAC_PI_2,
        shadow_dead_zone: 0.01,
        shadow_depth_bias: 0.0,
        range_factor: 1.0,
        flags: SwtorLocalLightSource::build_flags(
            characters, specular, bump, reflect, heightmaps, granny, speed_tree, water, false,
            false, false, false,
        ),
        gobo_uv_rect: [0.0; 4],
        falloff_v: -1.0,
        ramp_v: -1.0,
        room: String::new(),
        restrict_to_room: false,
        fade: 1.0,
        target_fade: 1.0,
    }
}

/// Every bolt that is drawn in the next frame, each shot once, sorted by its key.
fn bolts_ahead(
    dt: f32,
    game: Option<&Game>,
    blasters: &BlasterBatchSystem,
    oracle: &ProjectileOracle,
    effects: &Query<&FxInstance>,
    places: &Query<&Transform, Without<BoltLight>>,
) -> Vec<Glow> {
    let plain = blasters
        .bolts_ahead(oracle, dt)
        .filter_map(|(id, at, colour)| Some((0, Glow::new(BoltKey::Plain(id), at, colour)?)));
    // Grenades and Force powers fly as effects too, and they are no bolts.
    let shot = effects.iter().filter_map(FxInstance::flying_bolt);
    let shot = shot.filter_map(|bolt| {
        let flight = oracle.in_flight().find(|p| p.tx_id == bolt.flight)?;
        let gun = holds_gun(flight.caster)
            && game.is_none_or(|g| g.world.ability(flight.ability).is_some_and(fires_gun));
        let key = match flight.shot.number {
            0 => BoltKey::Flight(bolt.flight.0),
            number => BoltKey::Shot(number),
        };
        let at = places.get(bolt.carrier).ok().filter(|_| gun)?;
        let glow = Glow::new(key, at.translation, bolt.colour)?;
        Some((bolt.flight.0, glow))
    });
    let mut found: Vec<(u64, Glow)> = plain.chain(shot).collect();
    // Of a bolt and its trail, the one that was launched first has the light.
    found.sort_by_key(|(flight, glow)| (glow.key, *flight));
    found.dedup_by_key(|(_, glow)| glow.key);
    found.into_iter().map(|(_, glow)| glow).collect()
}

/// Gives the blaster bolts nearest to the camera a light, as far as the limit on
/// effect lights allows. Runs after [`crate::fx::step_fx`], which writes the
/// budget, and after the oracle has moved the projectiles.
pub fn light_bolts(
    mut commands: Commands,
    time: Res<Time>,
    game: Option<Res<Game>>,
    mut state: ResMut<BoltLights>,
    budget: Res<EffectLightBudget>,
    (blasters, oracle): (Res<BlasterBatchSystem>, Res<ProjectileOracle>),
    effects: Query<&FxInstance>,
    cameras: Query<
        (&GlobalTransform, Has<viewer::MainCamera>),
        (With<Camera3d>, Without<BoltLight>),
    >,
    places: Query<&Transform, Without<BoltLight>>,
    mut lights: Query<
        (
            &mut Transform,
            &mut GlobalTransform,
            &mut SwtorLocalLightSource,
        ),
        With<BoltLight>,
    >,
) {
    let state = &mut *state;
    let on = game
        .as_ref()
        .map_or(state.without_game, |g| g.menu.gameplay.graphics.bolt_lights);
    if !on {
        for light in state.pool.drain(..) {
            commands.entity(light).try_despawn();
        }
        state.lit.clear();
        state.left.clear();
        return;
    }

    let dt = time.delta_secs();
    let mut glows = bolts_ahead(dt, game.as_deref(), &blasters, &oracle, &effects, &places);
    let flies = |key: &BoltKey| glows.binary_search_by_key(key, |g| g.key).is_ok();
    state.left.retain(flies);
    // Leaving an area takes the lights away. The bolts that still fly belong to
    // that area.
    let had = state.pool.len();
    state.pool.retain(|light| lights.contains(*light));
    if state.pool.len() < had {
        state.lit.clear();
        state.left.extend(glows.iter().map(|g| g.key));
    }
    // The light of a bolt that has just ended goes out where it was.
    let fading: Vec<Glow> = state
        .lit
        .drain(..)
        .filter(|old| glows.binary_search_by_key(&old.key, |g| g.key).is_err())
        .map(|old| Glow {
            ended: old.ended + dt,
            ..old
        })
        .filter(|old| old.ended < FADE)
        .collect();
    glows.retain(|g| !state.left.contains(&g.key));
    glows.extend(fading);

    let eye = view_camera(cameras.iter()).map(GlobalTransform::translation);
    let distance = |g: &Glow| eye.map_or(0.0, |eye| eye.distance_squared(g.at));
    glows.sort_by(|a, b| {
        distance(a)
            .total_cmp(&distance(b))
            .then_with(|| a.key.cmp(&b.key))
    });
    glows.truncate(budget.free());

    for (i, light) in state.pool.iter().enumerate() {
        let Ok((mut place, mut in_world, mut src)) = lights.get_mut(*light) else {
            continue;
        };
        let Some(glow) = glows.get(i) else {
            // Only a change is written, because each one has the light list made
            // again.
            if src.fade != 0.0 {
                src.fade = 0.0;
                src.intensity = 0.0;
            }
            continue;
        };
        // The light list is made before the next frame works out the transforms,
        // so the place in the world is written too.
        if place.translation != glow.at {
            *place = Transform::from_translation(glow.at);
            *in_world = GlobalTransform::from(*place);
        }
        let (colour, intensity) = (glow.colour.to_array(), glow.intensity());
        if src.fade != 1.0 || src.intensity != intensity || src.color != colour {
            src.fade = 1.0;
            src.intensity = intensity;
            src.color = colour;
        }
    }
    for glow in glows.iter().skip(state.pool.len()) {
        let place = Transform::from_translation(glow.at);
        let light = commands.spawn((
            BoltLight,
            place,
            GlobalTransform::from(place),
            source(glow.colour, glow.intensity()),
        ));
        state.pool.push(light.id());
    }
    state.lit = glows;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::blaster::{BlasterBoltMaterial, DEFAULT_BLASTER_CONFIG_ID};
    use bevy::time::TimeUpdateStrategy;
    use std::time::Duration;

    const DT: f32 = 0.02;

    fn fly(
        time: Res<Time>,
        places: Query<&GlobalTransform>,
        mut commands: Commands,
        mut blasters: ResMut<BlasterBatchSystem>,
        mut meshes: ResMut<Assets<Mesh>>,
        mut looks: ResMut<Assets<BlasterBoltMaterial>>,
    ) {
        let dt = time.delta_secs();
        blasters.step(dt, &places, None, &mut commands, &mut meshes, &mut looks);
    }

    /// How many lights the last frame changed.
    #[derive(Resource, Default)]
    struct Touched(usize);

    fn count(
        mut touched: ResMut<Touched>,
        lights: Query<(), Or<(Changed<SwtorLocalLightSource>, Changed<GlobalTransform>)>>,
        marked: Query<Entity, With<BoltLight>>,
    ) {
        touched.0 = marked.iter().filter(|e| lights.contains(*e)).count();
    }

    /// A program with the option on, 10 free places and a camera at the origin.
    fn app() -> App {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs_f32(
                DT,
            )))
            .init_resource::<BlasterBatchSystem>()
            .init_resource::<ProjectileOracle>()
            .init_resource::<Assets<Mesh>>()
            .init_resource::<Assets<BlasterBoltMaterial>>()
            .insert_resource(EffectLightBudget {
                limit: 10,
                ..default()
            })
            .insert_resource(BoltLights {
                without_game: true,
                ..default()
            })
            .init_resource::<Touched>()
            .add_systems(Update, (fly, light_bolts, count).chain());
        app.world_mut()
            .spawn((Camera3d::default(), GlobalTransform::IDENTITY));
        // The clock starts with the first frame.
        app.update();
        app
    }

    fn fire(app: &mut App, look: u64, from: Vec3, to: Vec3) {
        app.world_mut()
            .resource_mut::<BlasterBatchSystem>()
            .fire_bolt(look, None, from, to, 0.0, Some(40.0), None, None);
    }

    fn fire_far(app: &mut App, x: f32) {
        let from = Vec3::X * x;
        fire(app, DEFAULT_BLASTER_CONFIG_ID, from, from + Vec3::Z * 80.0);
    }

    /// The lights that shine, nearest to the camera first.
    fn lit(app: &mut App) -> Vec<(Vec3, SwtorLocalLightSource)> {
        let world = app.world_mut();
        let mut q = world.query::<(&GlobalTransform, &SwtorLocalLightSource)>();
        let mut out: Vec<_> = q
            .iter(world)
            .filter(|(_, src)| src.fade > 0.0)
            .map(|(at, src)| (at.translation(), src.clone()))
            .collect();
        out.sort_by(|a, b| a.0.length().total_cmp(&b.0.length()));
        out
    }

    fn entities(app: &mut App) -> Vec<Entity> {
        let world = app.world_mut();
        let mut q = world.query_filtered::<Entity, With<BoltLight>>();
        let mut out: Vec<_> = q.iter(world).collect();
        out.sort();
        out
    }

    #[test]
    fn a_bolt_carries_a_light_in_the_colour_it_is_drawn_with() {
        use viewer::swtor_lights::{
            SWTOR_LIGHT_FLAG_CASTS_SHADOWS, SWTOR_LIGHT_FLAG_DO_CHARACTERS,
            SWTOR_LIGHT_FLAG_DO_GRANNY, SWTOR_LIGHT_FLAG_DO_HEIGHTMAPS,
        };
        let mut app = app();
        let green = app
            .world_mut()
            .resource_mut::<BlasterBatchSystem>()
            .config_for_crystal(Some("GREEN"), None, None, None);
        fire(&mut app, green, Vec3::Y, Vec3::new(0.0, 1.0, 40.0));
        app.update();
        for _ in 0..5 {
            let shine = lit(&mut app);
            let [(shines, src)] = &shine[..] else {
                panic!("one bolt has one light");
            };
            let ahead = {
                let world = app.world();
                let oracle = world.resource::<ProjectileOracle>();
                let blasters = world.resource::<BlasterBatchSystem>();
                blasters.bolts_ahead(oracle, DT).next()
            };
            let (_, at, colour) = ahead.expect("it flies");
            assert!(shines.distance(at) < 1e-4, "{shines} is not {at}");
            let drawn = colour / colour.max_element();
            assert!(Vec3::from(src.color).distance(drawn) < 1e-5);
            assert_eq!((src.intensity, src.range), (INTENSITY, REACH));
            for bit in [
                SWTOR_LIGHT_FLAG_DO_CHARACTERS,
                SWTOR_LIGHT_FLAG_DO_GRANNY,
                SWTOR_LIGHT_FLAG_DO_HEIGHTMAPS,
            ] {
                assert_ne!(src.flags & bit, 0);
            }
            assert_eq!(src.flags & SWTOR_LIGHT_FLAG_CASTS_SHADOWS, 0);
            app.update();
        }
    }

    #[test]
    fn the_light_has_the_hue_of_a_recoloured_bolt_whatever_its_strength() {
        for strength in [0.2, 1.0, 5.0] {
            let hue = Vec3::new(0.1, 0.5, 1.0) * strength;
            let glow = Glow::new(BoltKey::Plain(1), Vec3::ZERO, hue).unwrap();
            assert!(glow.colour.distance(Vec3::new(0.1, 0.5, 1.0)) < 1e-5);
        }
        assert!(Glow::new(BoltKey::Plain(1), Vec3::ZERO, Vec3::ZERO).is_none());
    }

    #[test]
    fn bolts_take_only_the_places_that_other_lights_leave() {
        let mut app = app();
        for x in 0..15 {
            fire_far(&mut app, x as f32);
        }
        for (limit, others, bolts) in [
            (10, 0, 10),
            (10, 4, 6),
            (10, 10, 0),
            (24, 4, 15),
            (24, 20, 4),
        ] {
            {
                let mut budget = app.world_mut().resource_mut::<EffectLightBudget>();
                (budget.limit, budget.lit) = (limit, others);
            }
            app.update();
            let shine = lit(&mut app);
            assert_eq!(shine.len(), bolts, "{others} of {limit} are taken");
            assert!(others + shine.len() <= limit);
            for (i, (at, _)) in shine.iter().enumerate() {
                assert_eq!(at.x, i as f32, "the nearest bolts have the lights");
            }
        }
    }

    #[test]
    fn a_light_goes_out_soon_after_its_bolt_ends_and_serves_the_next_one() {
        let mut app = app();
        // It flies for 0.05 s.
        fire(
            &mut app,
            DEFAULT_BLASTER_CONFIG_ID,
            Vec3::ZERO,
            Vec3::X * 2.0,
        );
        app.update();
        let first = entities(&mut app);
        assert_eq!(first.len(), 1);
        while app.world().resource::<BlasterBatchSystem>().active_count() > 0 {
            app.update();
        }
        let mut last = INTENSITY;
        let mut frames = 0;
        loop {
            let shine = lit(&mut app);
            let [(at, src)] = &shine[..] else {
                break;
            };
            assert!(src.intensity < last, "it only gets weaker");
            assert!(at.distance(Vec3::X * 2.0) <= 40.0 * DT + 1e-3, "{at}");
            last = src.intensity;
            frames += 1;
            assert!(frames as f32 * DT <= FADE + 1e-3, "it goes out in time");
            app.update();
        }
        assert!(frames > 0);
        // Nothing changes any more, so the light list is left alone.
        app.update();
        assert_eq!(app.world().resource::<Touched>().0, 0);
        for _ in 0..3 {
            fire_far(&mut app, 1.0);
            app.update();
        }
        assert_eq!(lit(&mut app).len(), 3);
        assert!(
            entities(&mut app).contains(&first[0]),
            "the light is used again"
        );
    }

    #[test]
    fn an_unseen_bolt_has_no_light() {
        let mut app = app();
        fire_far(&mut app, 1.0);
        app.world_mut().resource_mut::<BlasterBatchSystem>().hide();
        app.update();
        assert!(entities(&mut app).is_empty());
    }

    #[test]
    fn no_light_is_left_when_the_option_is_off() {
        let mut app = app();
        fire_far(&mut app, 1.0);
        app.update();
        assert_eq!(lit(&mut app).len(), 1);
        app.world_mut().resource_mut::<BoltLights>().without_game = false;
        app.update();
        assert!(entities(&mut app).is_empty());
        // The bolt still flies, and gets its light back with the option.
        app.world_mut().resource_mut::<BoltLights>().without_game = true;
        app.update();
        assert_eq!(lit(&mut app).len(), 1);
    }

    #[test]
    fn a_change_of_area_puts_out_the_lights_and_new_bolts_have_theirs() {
        let mut app = app();
        fire_far(&mut app, 1.0);
        app.update();
        for light in entities(&mut app) {
            app.world_mut().despawn(light);
        }
        for _ in 0..3 {
            app.update();
            assert!(lit(&mut app).is_empty(), "the old bolt stays dark");
        }
        fire_far(&mut app, 2.0);
        app.update();
        let shine = lit(&mut app);
        assert_eq!(shine.len(), 1);
        assert_eq!(shine[0].0.x, 2.0);
    }

    #[test]
    fn a_light_stands_still_with_its_bolt_while_bolts_are_paused() {
        let mut app = app();
        fire_far(&mut app, 1.0);
        app.update();
        app.world_mut()
            .resource_mut::<BlasterBatchSystem>()
            .debug
            .pause = true;
        app.update();
        let at = lit(&mut app)[0].0;
        for _ in 0..10 {
            app.update();
            assert_eq!(lit(&mut app)[0].0, at);
        }
    }
}
