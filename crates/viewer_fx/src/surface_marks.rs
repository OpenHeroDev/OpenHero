//! The burn a blaster bolt leaves on a wall, the floor or an object.
//!
//! It looks like the burn on a character ([`blaster_marks`]), lasts as long and
//! has the same option and the same three sizes ([`MarkSize`]). The way it lies
//! on a surface comes from the lightsaber burns ([`saber_marks`]). It is cut out
//! of the triangles that are drawn there, so it never hangs past an edge, and it
//! goes when its object goes.
//!
//! - The projectiles report where they stopped at a surface
//!   ([`ProjectileOracle::struck`]). Each shot makes one mark. A bolt that misses
//!   its target makes one where it ends too.
//! - All the marks together are two meshes: one for the burns and one for the
//!   glow. Nothing is rebuilt while every mark is cold and none fades.
//!
//! [`blaster_marks`]: crate::blaster_marks
//! [`saber_marks`]: crate::saber_marks

use bevy::image::ImageAddressMode;
use bevy::prelude::*;
use swtor_world::collision::{Collision, Surface};
use viewer::{Game, MainCamera, Walk, area_to_bevy, bevy_to_area};

use crate::blaster::BATCHED_BOLT;
use crate::blaster_marks::{
    MarkSize, TEXTURE_SIZE, VARIANTS, burn_texel, glow_texel, turn_and_size,
};
use crate::body_marks::{CUT_SECS, FADE_SECS, GLOW_SECS};
use crate::bolt_hits::{BoltHits, fires_gun, left_at};
use crate::projectile_oracle::ProjectileOracle;
use crate::saber_marks::{
    self, BURN_ORDER, GLOW_ORDER, LIFT, Mark, cut_out, glow_colour, mesh_of, on_terrain, paint,
    show, spawn_marks,
};

/// The most marks at a time. The oldest goes first.
const MOST_MARKS: usize = 64;
/// Shots that end farther than this from the camera leave no mark, in metres.
const RANGE: f32 = 40.0;
/// How far before and after its end a bolt's line is searched, in metres. The
/// end is known to about 5 mm.
const REACH: f32 = 0.15;
/// How often the burns are drawn anew while one fades, in seconds.
const REDRAW_SECS: f32 = 0.1;

/// One bolt's burn: the pieces of the surface it covers.
struct Burn {
    at: Vec3,
    size: MarkSize,
    laid: f32,
    pieces: Vec<Mark>,
}

/// The burns of blaster bolts on the area's surfaces, the oldest first.
#[derive(Resource, Default)]
pub struct SurfaceMarks {
    burns: Vec<Burn>,
    /// The entities that draw the burns and the glow.
    drawn: Option<[(Entity, Handle<Mesh>); 2]>,
    /// How many were made so far. It decides the look of the next one.
    made: u32,
    changed: bool,
    burns_drawn: f32,
}

impl SurfaceMarks {
    /// How many marks there are.
    pub fn len(&self) -> usize {
        self.burns.len()
    }

    pub fn is_empty(&self) -> bool {
        self.burns.is_empty()
    }

    fn clear(&mut self) {
        self.changed |= !self.burns.is_empty();
        self.burns.clear();
    }

    /// Takes away the marks that are over, or whose object is gone.
    fn expire(&mut self, now: f32, area: &Collision) {
        let before = self.burns.len();
        self.burns.retain(|b| {
            now - b.laid < CUT_SECS && b.pieces.iter().all(|p| area.surface_active(p.surface))
        });
        self.changed |= self.burns.len() != before;
    }

    /// Burns the surface that a bolt met at `end` on its `way`.
    fn burn(&mut self, end: Vec3, way: Vec3, size: MarkSize, now: f32, area: &Collision) {
        let Some(way) = way.try_normalize() else {
            return;
        };
        let (from, to) = (end - way * REACH, end + way * REACH);
        let Some(hit) = area.segment_hit(bevy_to_area(from), bevy_to_area(to)) else {
            return;
        };
        let (at, normal) = (area_to_bevy(hit.point), area_to_bevy(hit.normal));
        let Some(normal) = normal.try_normalize() else {
            return;
        };
        self.changed = true;
        // A second bolt on the same spot heats the mark that is there. A bolt that
        // burns a larger mark makes its own.
        if let Some(i) = self
            .burns
            .iter()
            .position(|b| b.size >= size && b.at.distance(at) < b.size.same_spot())
        {
            let mut again = self.burns.remove(i);
            again.laid = now;
            self.burns.push(again);
            return;
        }
        let (turn, spread) = turn_and_size(self.made);
        let variant = self.made % VARIANTS;
        self.made = self.made.wrapping_add(1);
        let along = Quat::from_axis_angle(normal, turn) * normal.any_orthonormal_vector();
        let across = normal.cross(along);
        let half = size.half_width() * spread;
        let corner = |x: f32, y: f32| at + (along * x + across * y) * half;
        let outline = [
            corner(-1.0, -1.0),
            corner(1.0, -1.0),
            corner(1.0, 1.0),
            corner(-1.0, 1.0),
        ];
        // The variants stand side by side in the texture.
        let uv = |p: Vec3| {
            let d = (p - at) / half;
            let u = (0.5 + 0.5 * d.dot(along)).clamp(0.0, 1.0);
            [
                (variant as f32 + u) / VARIANTS as f32,
                0.5 + 0.5 * d.dot(across),
            ]
        };
        let pieces = if hit.surface == Surface::Terrain {
            vec![(on_terrain(outline, area), hit.surface)]
        } else {
            cut_out(outline, normal, area)
        };
        let pieces: Vec<Mark> = pieces
            .into_iter()
            .map(|(piece, surface)| Mark {
                points: piece
                    .into_iter()
                    .map(|p| (p + normal * LIFT, uv(p)))
                    .collect(),
                normal,
                laid: now,
                surface,
            })
            .collect();
        if pieces.is_empty() {
            return;
        }
        if self.burns.len() >= MOST_MARKS {
            self.burns.remove(0);
        }
        self.burns.push(Burn {
            at,
            size,
            laid: now,
            pieces,
        });
    }
}

/// How much of a burn is left `age` seconds after the hit.
fn burn_strength(age: f32) -> f32 {
    ((CUT_SECS - age) / FADE_SECS).clamp(0.0, 1.0)
}

/// Every variant's texture for one layer, side by side.
fn sheet(texel: fn(u32, f32, f32) -> [f32; 4]) -> Image {
    let (width, height) = TEXTURE_SIZE;
    paint(
        (width * VARIANTS, height),
        ImageAddressMode::ClampToEdge,
        |u, v| {
            let place = u * VARIANTS as f32;
            let variant = (place as u32).min(VARIANTS - 1);
            texel(variant, place - variant as f32, v)
        },
    )
}

/// Burns the surfaces where this frame's gun shots stopped, and draws the
/// marks.
#[allow(clippy::too_many_arguments)]
pub fn mark_surfaces(
    mut commands: Commands,
    time: Res<Time>,
    game: Option<Res<Game>>,
    walk: Option<Res<Walk>>,
    (mut oracle, bolts): (ResMut<ProjectileOracle>, Res<BoltHits>),
    mut state: ResMut<SurfaceMarks>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut images: ResMut<Assets<Image>>,
    camera: Query<&GlobalTransform, With<MainCamera>>,
    alive: Query<(), With<Mesh3d>>,
) {
    let struck = if oracle.struck.is_empty() {
        Vec::new()
    } else {
        std::mem::take(&mut oracle.struck)
    };
    if struck.is_empty() && state.burns.is_empty() && !state.changed {
        return;
    }
    let state = &mut *state;
    // Leaving an area takes its entities away, these two among them.
    if let Some(drawn) = &state.drawn
        && !drawn.iter().all(|(entity, _)| alive.contains(*entity))
    {
        for (entity, _) in drawn {
            commands.entity(*entity).try_despawn();
        }
        state.drawn = None;
        state.clear();
    }
    let game = game.as_deref();
    let on = game.is_none_or(|g| g.menu.gameplay.graphics.blaster_marks);
    // Grenades and Force powers fly too, and burn no hole.
    let shot = |ability| {
        game.and_then(|g| g.world.ability(ability))
            .is_none_or(fires_gun)
    };
    let area = walk.as_ref().map(|w| w.collision.as_ref());
    let now = time.elapsed_secs();
    if let Some(area) = area.filter(|a| on && !a.is_empty()) {
        state.expire(now, area);
        let eye = camera.iter().next().map(GlobalTransform::translation);
        for ev in &struck {
            let gun = ev.projectile_name == BATCHED_BOLT
                || crate::fx::holds_gun(ev.caster) && shot(ev.ability);
            if gun && eye.is_none_or(|eye| eye.distance_squared(ev.position) <= RANGE * RANGE) {
                let size = game.map_or(MarkSize::Medium, |g| {
                    let fired = left_at(g.world.now, ev.age);
                    bolts.mark_size(g, ev.caster, ev.ability, fired)
                });
                state.burn(ev.position, ev.direction, size, now, area);
            }
        }
    } else {
        state.clear();
    }

    if state.burns.is_empty() {
        if std::mem::take(&mut state.changed)
            && let Some(drawn) = &state.drawn
        {
            for (entity, _) in drawn {
                commands.entity(*entity).try_insert(Visibility::Hidden);
            }
        }
        return;
    }
    let drawn = state.drawn.get_or_insert_with(|| {
        let mut layer = |texel, look| {
            spawn_marks(
                &mut commands,
                &mut meshes,
                &mut materials,
                &mut images,
                sheet(texel),
                look,
            )
        };
        [
            layer(burn_texel, (AlphaMode::Blend, BURN_ORDER, "blaster burns")),
            layer(
                glow_texel,
                (AlphaMode::Add, GLOW_ORDER, "blaster burn glow"),
            ),
        ]
    });
    let ages = || state.burns.iter().map(|b| now - b.laid);
    let glowing = ages().any(|age| age < GLOW_SECS + 0.1);
    let fading = ages().any(|age| age > CUT_SECS - FADE_SECS);
    let changed = std::mem::take(&mut state.changed);
    let due = !(0.0..REDRAW_SECS).contains(&(now - state.burns_drawn));
    let layer = |colour: &dyn Fn(f32) -> Option<[f32; 4]>| {
        let shown: Vec<_> = state
            .burns
            .iter()
            .filter_map(|b| Some((b, colour(now - b.laid)?)))
            .flat_map(|(b, colour)| b.pieces.iter().map(move |piece| (piece, colour)))
            .collect();
        mesh_of(shown.into_iter())
    };
    if changed || fading && due {
        state.burns_drawn = now;
        let mesh = layer(&|age| Some([1.0, 1.0, 1.0, burn_strength(age)]));
        show(&mut commands, &mut meshes, &drawn[0], mesh);
    }
    if changed || glowing {
        let mesh = layer(&|age| {
            let share = age / GLOW_SECS;
            let glow = || {
                glow_colour(share * saber_marks::GLOW_SECS)
                    .extend(1.0)
                    .to_array()
            };
            (share < 1.0).then(glow)
        });
        show(&mut commands, &mut meshes, &drawn[1], mesh);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use swtor_world::collision::Triangle;

    /// A wall on the plane x = 1, 4 m wide and 4 m high, as two triangles.
    fn wall() -> Collision {
        let p = |y: f32, z: f32| bevy_to_area(Vec3::new(1.0, y, z));
        Collision::from_triangles([
            Triangle::new(p(0.0, -2.0), p(4.0, -2.0), p(4.0, 2.0)),
            Triangle::new(p(0.0, -2.0), p(4.0, 2.0), p(0.0, 2.0)),
        ])
    }

    fn points(marks: &SurfaceMarks) -> impl Iterator<Item = &(Vec3, [f32; 2])> {
        marks
            .burns
            .iter()
            .flat_map(|b| b.pieces.iter().flat_map(|p| &p.points))
    }

    #[test]
    fn a_bolt_burns_a_small_mark_flat_on_the_wall() {
        let (area, mut marks) = (wall(), SurfaceMarks::default());
        let end = Vec3::new(0.998, 1.0, 0.5);
        marks.burn(end, Vec3::new(1.0, -0.2, 0.3), MarkSize::Medium, 0.0, &area);
        assert_eq!(marks.len(), 1);
        let widest = MarkSize::Medium.half_width() * 1.5 * 1.1;
        for (p, uv) in points(&marks) {
            assert!((p.x - (1.0 - LIFT)).abs() < 1e-4, "off the wall: {p}");
            assert!(p.distance(end) < widest + 0.02, "{p}");
            // The first mark has the first variant's third of the texture.
            assert!((-1e-3..=1.0 / VARIANTS as f32 + 1e-3).contains(&uv[0]));
            assert!((-1e-3..=1.001).contains(&uv[1]));
        }
    }

    #[test]
    fn a_mark_at_an_edge_does_not_hang_past_it() {
        let (area, mut marks) = (wall(), SurfaceMarks::default());
        marks.burn(
            Vec3::new(1.0, 3.99, 0.0),
            Vec3::X,
            MarkSize::Medium,
            0.0,
            &area,
        );
        assert_eq!(marks.len(), 1);
        assert!(points(&marks).all(|(p, _)| p.y < 4.0 + 1e-3));
    }

    #[test]
    fn a_bolt_that_ends_in_the_air_burns_nothing() {
        let (area, mut marks) = (wall(), SurfaceMarks::default());
        marks.burn(
            Vec3::new(0.0, 1.0, 0.0),
            Vec3::X,
            MarkSize::Medium,
            0.0,
            &area,
        );
        marks.burn(
            Vec3::new(1.0, 1.0, 0.0),
            Vec3::ZERO,
            MarkSize::Medium,
            0.0,
            &area,
        );
        assert!(marks.is_empty());
    }

    #[test]
    fn a_second_bolt_on_the_same_spot_heats_the_mark_again() {
        let (area, mut marks) = (wall(), SurfaceMarks::default());
        marks.burn(
            Vec3::new(1.0, 1.0, 0.0),
            Vec3::X,
            MarkSize::Medium,
            0.0,
            &area,
        );
        marks.burn(
            Vec3::new(1.0, 1.01, 0.0),
            Vec3::X,
            MarkSize::Medium,
            5.0,
            &area,
        );
        assert_eq!(marks.len(), 1);
        marks.expire(CUT_SECS + 1.0, &area);
        assert_eq!(marks.len(), 1);
        marks.expire(CUT_SECS + 5.1, &area);
        assert!(marks.is_empty());
    }

    #[test]
    fn a_size_scales_the_mark_and_the_spot_it_heats() {
        let area = wall();
        let mut last = 0.0;
        for size in [MarkSize::Small, MarkSize::Medium, MarkSize::Large] {
            let mut marks = SurfaceMarks::default();
            let at = Vec3::new(1.0, 1.0, 0.0);
            marks.burn(at, Vec3::X, size, 0.0, &area);
            let half = points(&marks)
                .map(|(p, _)| (p.with_x(1.0) - at).length())
                .fold(0.0, f32::max)
                / std::f32::consts::SQRT_2;
            assert!(
                (half / size.half_width() - 1.0).abs() < 0.11,
                "{size:?}: {half}"
            );
            assert!(half > last);
            last = half;
            for (apart, count) in [(0.9, 1), (1.1, 2)] {
                let beside = at + Vec3::Y * size.same_spot() * apart;
                marks.burn(beside, Vec3::X, size, 1.0, &area);
                assert_eq!(marks.len(), count, "{size:?}");
            }
        }
    }

    #[test]
    fn a_larger_shot_beside_a_smaller_mark_makes_its_own() {
        let (area, mut marks) = (wall(), SurfaceMarks::default());
        let at = Vec3::new(1.0, 1.0, 0.0);
        marks.burn(at, Vec3::X, MarkSize::Small, 0.0, &area);
        marks.burn(at, Vec3::X, MarkSize::Large, 1.0, &area);
        assert_eq!(marks.len(), 2);
        marks.burn(at, Vec3::X, MarkSize::Small, 2.0, &area);
        assert_eq!(marks.len(), 2);
    }

    #[test]
    fn the_oldest_mark_makes_room() {
        let (area, mut marks) = (wall(), SurfaceMarks::default());
        for i in 0..MOST_MARKS + 3 {
            let at = Vec3::new(1.0, 0.3 + 0.05 * i as f32, (i % 5) as f32 * 0.2);
            marks.burn(at, Vec3::X, MarkSize::Medium, i as f32 * 0.01, &area);
        }
        assert_eq!(marks.len(), MOST_MARKS);
        assert!(marks.burns[0].laid > 0.02);
    }
}
