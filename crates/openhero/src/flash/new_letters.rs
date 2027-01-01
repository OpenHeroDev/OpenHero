//! Makes the empty pictures for the letters of new text sizes.
//!
//! Bevy draws the letters of each font at each size into a picture of their
//! own. It makes the picture when the first letter is drawn, and fills it dot by
//! dot, which takes about a millisecond. The texts of a window have a dozen
//! sizes or more, and every step of its size bar gives them new ones. An empty
//! picture that is there before costs next to nothing.

use std::hash::BuildHasher;

use bevy::asset::RenderAssetUsages;
use bevy::image::{DynamicTextureAtlasBuilder, TextureAtlasLayout};
use bevy::platform::hash::FixedHasher;
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use bevy::text::{
    ComputedTextBlock, FontAtlas, FontAtlasKey, FontAtlasSet, FontHinting, FontSmoothing,
};

/// The side of a picture, as Bevy has it.
const SIDE: u32 = 512;
/// The side of a picture for small letters. Each time a letter is added, all of
/// the picture goes to the graphics chip again, so a small one saves that too.
const SMALL_SIDE: u32 = 256;
/// Letters of up to so many pixels are small. All letters and digits of a font
/// have room in the small picture then. Bevy adds another one if it gets full.
const SMALL: f32 = 24.0;

/// Runs between Bevy's two systems for text. The first one chooses the font and
/// the size for each part of a text, and the second one draws its letters.
pub(super) fn make_pictures(
    mut letters: ResMut<FontAtlasSet>,
    mut images: ResMut<Assets<Image>>,
    texts: Query<(&ComputedTextBlock, &FontHinting), Changed<ComputedTextBlock>>,
) {
    for (text, hinting) in &texts {
        for run in text.buffer().lines().flat_map(|line| line.runs()) {
            // The same key as in Bevy's `update_text_layout_info`. OpenHero has
            // no text without smooth edges.
            let font = run.font();
            let key = FontAtlasKey {
                id: font.data.id() as u32,
                index: font.index,
                font_size_bits: run.font_size().to_bits(),
                variations_hash: FixedHasher.hash_one(run.normalized_coords()),
                hinting: *hinting,
                font_smoothing: FontSmoothing::AntiAliased,
            };
            if !letters.contains_key(&key) {
                let side = if run.font_size() <= SMALL {
                    SMALL_SIDE
                } else {
                    SIDE
                };
                letters.insert(key, vec![empty_picture(side, &mut images)]);
            }
        }
    }
}

/// What `FontAtlas::new` makes, without its slow way to fill the picture.
fn empty_picture(side: u32, images: &mut Assets<Image>) -> FontAtlas {
    let image = Image::new(
        Extent3d {
            width: side,
            height: side,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        vec![0; (side * side * 4) as usize],
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::MAIN_WORLD | RenderAssetUsages::RENDER_WORLD,
    );
    let size = UVec2::splat(side);
    FontAtlas {
        dynamic_texture_atlas_builder: DynamicTextureAtlasBuilder::new(size, 2),
        glyph_to_atlas_index: default(),
        texture_atlas: TextureAtlasLayout::new_empty(size),
        texture: images.add(image),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::text::TextLayoutInfo;
    use bevy::ui::widget::{measure_text_system, text_system};

    const WORDS: &str = "The quick brown fox jumps over the lazy dog 0123456789 (+%)";
    /// The sizes of the texts in the window, in pixels.
    const SIZES: [f32; 6] = [9.5, 11.0, 14.4, 24.0, 25.0, 61.0];

    /// A screen with one text in each size, laid out by Bevy's own systems.
    fn screen(ours: bool) -> App {
        let mut app = App::new();
        app.add_plugins((
            MinimalPlugins,
            AssetPlugin::default(),
            bevy::window::WindowPlugin::default(),
            bevy::input::InputPlugin,
            ImagePlugin::default(),
            bevy::mesh::MeshPlugin,
            bevy::camera::CameraPlugin,
            bevy::text::TextPlugin,
            bevy::ui::UiPlugin,
        ))
        .init_asset::<TextureAtlasLayout>();
        if ours {
            let between = make_pictures.after(measure_text_system).before(text_system);
            app.add_systems(PostUpdate, between);
        }
        app.world_mut().spawn(Camera2d);
        // The font is there after a few frames.
        for _ in 0..3 {
            app.update();
        }
        for size in SIZES {
            app.world_mut().spawn((
                Text::new(WORDS),
                TextFont {
                    font_size: FontSize::Px(size),
                    ..default()
                },
                Node {
                    position_type: PositionType::Absolute,
                    width: Val::Px(400.0),
                    ..default()
                },
            ));
        }
        app.update();
        app
    }

    /// Every letter on the screen: the size of its text, where it is, and its
    /// dots.
    fn drawn(app: &mut App) -> Vec<(f32, Vec2, Vec2, Vec<u8>)> {
        let world = app.world_mut();
        let mut texts = world.query::<(&TextFont, &TextLayoutInfo)>();
        let images = world.resource::<Assets<Image>>();
        let mut found = Vec::new();
        for (font, text) in texts.iter(world) {
            let FontSize::Px(size) = font.font_size else {
                panic!("a size in pixels");
            };
            for letter in &text.glyphs {
                let info = &letter.atlas_info;
                let picture = images.get(info.texture).expect("the picture is there");
                let (from, to) = (info.rect.min.as_uvec2(), info.rect.max.as_uvec2());
                let row = picture.width() as usize * 4;
                let data = picture.data.as_ref().expect("its dots too");
                let dots = (from.y..to.y)
                    .flat_map(|y| {
                        let line = y as usize * row;
                        &data[line + from.x as usize * 4..line + to.x as usize * 4]
                    })
                    .copied()
                    .collect();
                found.push((size, letter.position, info.offset, dots));
            }
        }
        found
    }

    #[test]
    fn letters_look_the_same_as_with_bevys_pictures() {
        let (mut ours, mut bevys) = (screen(true), screen(false));
        let letters = drawn(&mut ours);
        assert!(
            letters.len() > SIZES.len() * 40,
            "{} letters",
            letters.len()
        );
        assert!(letters.iter().any(|(.., dots)| dots.iter().any(|d| *d > 0)));
        assert!(letters == drawn(&mut bevys), "the letters differ");
    }

    #[test]
    fn bevy_draws_into_the_pictures_that_are_there() {
        let sides = |app: &App| {
            let images = app.world().resource::<Assets<Image>>();
            let mut sides: Vec<_> = app
                .world()
                .resource::<FontAtlasSet>()
                .iter()
                .map(|(key, pictures)| {
                    let [picture] = &pictures[..] else {
                        panic!("{} pictures for one size", pictures.len());
                    };
                    assert!(!picture.glyph_to_atlas_index.is_empty(), "no letter in it");
                    let side = images.get(&picture.texture).unwrap().width();
                    (f32::from_bits(key.font_size_bits), side)
                })
                .collect();
            sides.sort_by(|a, b| a.0.total_cmp(&b.0));
            sides
        };
        // A key that differs from Bevy's would leave an empty picture of ours
        // beside one of Bevy's.
        let small = |size: f32| if size <= SMALL { SMALL_SIDE } else { SIDE };
        assert_eq!(sides(&screen(true)), SIZES.map(|s| (s, small(s))));
        assert_eq!(sides(&screen(false)), SIZES.map(|s| (s, SIDE)));
    }
}
