//! Makes the new textures of a frame on several threads.
//!
//! Every new [`Image`] is copied into memory from which the graphics chip takes
//! it. Bevy does this for one image after the other, on the thread that draws.
//! In a log from a Steam Deck, one MB took between 1 and 2 ms. An area has
//! several hundred MB, and props that come into view in play bring up to 8 MB
//! in one frame.
//!
//! [`make_side_by_side`] runs just before Bevy's own system and shares the
//! images between the threads. What it leaves is done by Bevy as before.

use bevy::prelude::*;
use bevy::render::render_asset::{
    ExtractedAssets, PrepareAssetError, RenderAsset, RenderAssets, prepare_assets,
};
use bevy::render::render_resource::DefaultImageSampler;
use bevy::render::renderer::{RenderDevice, RenderQueue};
use bevy::render::texture::GpuImage;
use bevy::render::{Render, RenderApp, RenderSystems};
use bevy::tasks::ComputeTaskPool;

/// How many bytes of new textures a frame has to have before they are shared
/// between threads. Handing out the work takes longer than less than this.
const WORTH_SHARING: usize = 1024 * 1024;

/// Makes the textures of a frame on several threads.
pub struct ImageUploadsPlugin;

impl Plugin for ImageUploadsPlugin {
    fn build(&self, app: &mut App) {
        if let Some(render_app) = app.get_sub_app_mut(RenderApp) {
            render_app.add_systems(
                Render,
                make_side_by_side
                    .in_set(RenderSystems::PrepareAssets)
                    .before(prepare_assets::<GpuImage>),
            );
        }
    }
}

/// Takes the images out of `extracted` that get a new texture, if they are
/// worth sharing. `keeps_texture` tells whether an image is written into the
/// texture that it has already.
fn take_new(
    extracted: &mut ExtractedAssets<GpuImage>,
    keeps_texture: impl Fn(AssetId<Image>, &Image) -> bool,
) -> Vec<(AssetId<Image>, Image)> {
    // Bevy's system forgets the removed ones before it makes the new ones, so
    // one that is both has to wait for it.
    let removed = &extracted.removed;
    let is_new = |id: AssetId<Image>, image: &Image| {
        image.data.is_some() && !removed.contains(&id) && !keeps_texture(id, image)
    };
    let (mut count, mut bytes) = (0, 0);
    for (id, image) in &extracted.extracted {
        if is_new(*id, image) {
            count += 1;
            bytes += image.data.as_ref().map_or(0, Vec::len);
        }
    }
    if count < 2 || bytes < WORTH_SHARING {
        return Vec::new();
    }
    extracted
        .extracted
        .extract_if(.., |(id, image)| is_new(*id, image))
        .collect()
}

/// Makes the textures of new images, each as one task.
pub fn make_side_by_side(
    mut extracted: ResMut<ExtractedAssets<GpuImage>>,
    mut textures: ResMut<RenderAssets<GpuImage>>,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
    sampler: Res<DefaultImageSampler>,
) {
    let new = take_new(&mut extracted, |id, image| {
        textures
            .get(id)
            .is_some_and(|old| old.texture_descriptor == image.texture_descriptor)
    });
    if new.is_empty() {
        return;
    }
    let made = ComputeTaskPool::get().scope(|scope| {
        for (id, image) in new {
            let mut with = (
                Res::clone(&device),
                Res::clone(&queue),
                Res::clone(&sampler),
            );
            scope.spawn(async move { (id, GpuImage::prepare_asset(image, id, &mut with, None)) });
        }
    });
    for (id, texture) in made {
        match texture {
            Ok(texture) => {
                textures.insert(id, texture);
            }
            // Bevy's system tries these again.
            Err(PrepareAssetError::RetryNextUpdate(image)) => {
                extracted.extracted.push((id, image));
            }
            Err(PrepareAssetError::AsBindGroupError(error)) => {
                error!("the texture of an image could not be made: {error}");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use bevy::asset::{RenderAssetUsages, uuid::Uuid};

    use super::*;

    fn id(n: u128) -> AssetId<Image> {
        AssetId::Uuid {
            uuid: Uuid::from_u128(n),
        }
    }

    fn image(bytes: usize) -> Image {
        Image {
            data: Some(vec![0; bytes]),
            asset_usage: RenderAssetUsages::RENDER_WORLD,
            ..default()
        }
    }

    fn extracted(images: Vec<(u128, Image)>) -> ExtractedAssets<GpuImage> {
        ExtractedAssets {
            extracted: images.into_iter().map(|(n, i)| (id(n), i)).collect(),
            ..default()
        }
    }

    fn ids(images: &[(AssetId<Image>, Image)]) -> Vec<AssetId<Image>> {
        images.iter().map(|(id, _)| *id).collect()
    }

    #[test]
    fn a_single_image_and_small_ones_are_left_to_bevy() {
        let mut one = extracted(vec![(1, image(2 * WORTH_SHARING))]);
        assert!(take_new(&mut one, |_, _| false).is_empty());
        assert_eq!(ids(&one.extracted), [id(1)]);

        let small = WORTH_SHARING / 4;
        let mut few = extracted(vec![(1, image(small)), (2, image(small))]);
        assert!(take_new(&mut few, |_, _| false).is_empty());
        assert_eq!(ids(&few.extracted), [id(1), id(2)]);
    }

    #[test]
    fn only_images_that_need_a_new_texture_are_shared() {
        let empty = Image {
            data: None,
            ..image(0)
        };
        let mut all = extracted(vec![
            (1, image(WORTH_SHARING)),
            (2, empty),
            (3, image(8)),
            (4, image(WORTH_SHARING)),
            (5, image(8)),
        ]);
        // The third one is written into the texture that it has, and the last
        // one was removed and added again in the same frame.
        all.removed.insert(id(5));
        let new = take_new(&mut all, |n, _| n == id(3));
        assert_eq!(ids(&new), [id(1), id(4)]);
        assert_eq!(ids(&all.extracted), [id(2), id(3), id(5)]);
    }
}
