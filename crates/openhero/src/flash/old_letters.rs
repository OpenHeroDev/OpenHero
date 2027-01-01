//! Frees the pictures of letters that no text uses any more.
//!
//! Bevy keeps a picture of 512 by 512 pixels for each font at each size a text
//! ever had, once in memory and once on the GPU, until the game closes. A
//! window that is sized, or a HUD scale that is tried out, has its texts at
//! many sizes in turn, and every step added some 20 MB that never went away.

use std::collections::HashSet;

use bevy::prelude::*;
use bevy::text::{FontAtlasSet, TextLayoutInfo};

/// As many can stay without a look at them. A screen full of windows uses fewer.
const MANY: usize = 48;
/// How many have to be added before the next look.
const MORE: usize = 24;

/// Runs once all texts are laid out, so that each one says which pictures it
/// is drawn with.
pub(super) fn forget(
    mut letters: ResMut<FontAtlasSet>,
    texts: Query<&TextLayoutInfo>,
    mut kept: Local<usize>,
    mut told: Local<f32>,
    time: Res<Time<Real>>,
) {
    let before = letters.len();
    if before < MANY.max(*kept + MORE) {
        return;
    }
    let used: HashSet<AssetId<Image>> = texts
        .iter()
        .flat_map(|text| &text.glyphs)
        .map(|letter| letter.atlas_info.texture)
        .collect();
    letters.retain(|_, pictures| pictures.iter().any(|p| used.contains(&p.texture.id())));
    *kept = letters.len();
    let now = time.elapsed_secs();
    if before > *kept && (*told == 0.0 || now - *told > 60.0) {
        *told = now;
        info!(
            "letters of {} old text sizes freed, {} in use",
            before - *kept,
            *kept
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::text::{
        FontAtlas, FontAtlasKey, FontHinting, FontSmoothing, GlyphAtlasInfo, PositionedGlyph,
    };

    #[test]
    fn letters_in_use_stay_and_the_rest_goes() {
        let mut app = App::new();
        app.init_resource::<FontAtlasSet>()
            .init_resource::<Time<Real>>()
            .insert_resource(Assets::<Image>::default())
            .add_systems(Update, forget);
        let world = app.world_mut();
        let add = |world: &mut World, size: u32| {
            let mut images = world.resource_mut::<Assets<Image>>();
            let atlas = FontAtlas::new(&mut images, UVec2::splat(4), FontSmoothing::AntiAliased);
            let picture = atlas.texture.id();
            let key = FontAtlasKey {
                id: 1,
                index: 0,
                font_size_bits: size,
                variations_hash: 0,
                hinting: FontHinting::Disabled,
                font_smoothing: FontSmoothing::AntiAliased,
            };
            let mut letters = world.resource_mut::<FontAtlasSet>();
            letters.insert(key, vec![atlas]);
            picture
        };
        let pictures: Vec<_> = (0..MANY as u32 - 1).map(|n| add(world, n)).collect();
        for picture in [pictures[3], pictures[40]] {
            let letter = PositionedGlyph {
                position: Vec2::ZERO,
                atlas_info: GlyphAtlasInfo {
                    texture: picture,
                    rect: Rect::default(),
                    offset: Vec2::ZERO,
                    is_alpha_mask: true,
                },
                section_index: 0,
                line_index: 0,
            };
            world.spawn(TextLayoutInfo {
                glyphs: vec![letter],
                ..default()
            });
        }
        let count = |app: &App| app.world().resource::<FontAtlasSet>().len();
        app.update();
        assert_eq!(count(&app), MANY - 1, "few enough to leave them");
        add(app.world_mut(), 900);
        app.update();
        assert_eq!(count(&app), 2);
        let left: Vec<u32> = app
            .world()
            .resource::<FontAtlasSet>()
            .keys()
            .map(|k| k.font_size_bits)
            .collect();
        assert!(left.contains(&3) && left.contains(&40), "{left:?}");
        // A few more do not bring the next look.
        for n in 1000..1000 + MANY as u32 - 3 {
            add(app.world_mut(), n);
        }
        app.update();
        assert_eq!(count(&app), MANY - 1);
    }
}
