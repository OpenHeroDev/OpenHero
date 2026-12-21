//! DDS textures from the install as Bevy images. The decoding is
//! [`fmt_swtor::dds`], which needs no rendering and is tested there; this
//! only wraps its pixels in an sRGB image.

use bevy::asset::RenderAssetUsages;
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};

/// The pixels of a `.dds` file as an sRGB image, releasing the CPU copy after
/// GPU upload.
pub fn image(bytes: &[u8]) -> Result<Image, String> {
    if let Ok(gpu) = fmt_swtor::dds::read_gpu(bytes, None)
        && matches!(
            gpu.format,
            fmt_swtor::dds::GpuFormat::Bc1
                | fmt_swtor::dds::GpuFormat::Bc2
                | fmt_swtor::dds::GpuFormat::Bc3
                | fmt_swtor::dds::GpuFormat::Bc5
                | fmt_swtor::dds::GpuFormat::Bc7
        )
    {
        return Ok(compressed_image(&gpu, false));
    }
    let decoded = fmt_swtor::dds::read(bytes)?;
    Ok(Image::new(
        Extent3d {
            width: decoded.width,
            height: decoded.height,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        decoded.rgba,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::RENDER_WORLD,
    ))
}

/// Wraps a GPU-compressed (`BC1`/`BC2`/`BC3`/`BC4`/`BC5`/`BC7`) DDS mip chain
/// directly as a Bevy [`Image`] with `RenderAssetUsages::RENDER_WORLD` so zero
/// CPU decompression or duplicate CPU pixel storage occurs.
pub fn compressed_image(tex: &fmt_swtor::dds::GpuTexture, linear: bool) -> Image {
    let format = match (tex.format, linear) {
        (fmt_swtor::dds::GpuFormat::Bc1, false) => TextureFormat::Bc1RgbaUnormSrgb,
        (fmt_swtor::dds::GpuFormat::Bc1, true) => TextureFormat::Bc1RgbaUnorm,
        (fmt_swtor::dds::GpuFormat::Bc2, false) => TextureFormat::Bc2RgbaUnormSrgb,
        (fmt_swtor::dds::GpuFormat::Bc2, true) => TextureFormat::Bc2RgbaUnorm,
        (fmt_swtor::dds::GpuFormat::Bc3, false) => TextureFormat::Bc3RgbaUnormSrgb,
        (fmt_swtor::dds::GpuFormat::Bc3, true) => TextureFormat::Bc3RgbaUnorm,
        (fmt_swtor::dds::GpuFormat::Bc4, _) => TextureFormat::Bc4RUnorm,
        (fmt_swtor::dds::GpuFormat::Bc5, _) => TextureFormat::Bc5RgUnorm,
        (fmt_swtor::dds::GpuFormat::Bc7, false) => TextureFormat::Bc7RgbaUnormSrgb,
        (fmt_swtor::dds::GpuFormat::Bc7, true) => TextureFormat::Bc7RgbaUnorm,
    };
    let mut image = Image::new(
        Extent3d {
            width: tex.width,
            height: tex.height,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        tex.data.clone(),
        format,
        RenderAssetUsages::RENDER_WORLD,
    );
    image.texture_descriptor.mip_level_count = tex.mip_count;
    image
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dds_header(width: u32, height: u32, fourcc: &[u8; 4], mips: u32) -> Vec<u8> {
        let mut bytes = vec![0u8; 128];
        bytes[0..4].copy_from_slice(b"DDS ");
        bytes[4..8].copy_from_slice(&124u32.to_le_bytes());
        bytes[12..16].copy_from_slice(&height.to_le_bytes());
        bytes[16..20].copy_from_slice(&width.to_le_bytes());
        bytes[28..32].copy_from_slice(&mips.to_le_bytes());
        bytes[76..80].copy_from_slice(&32u32.to_le_bytes());
        bytes[84..88].copy_from_slice(fourcc);
        bytes
    }

    #[test]
    fn bc1_and_bc3_use_compressed_image_with_render_world() {
        let mut bc1 = dds_header(8, 8, b"DXT1", 2);
        bc1.extend_from_slice(&[0x11u8; 4 * 8 + 8]);
        let img1 = image(&bc1).expect("BC1 loads");
        assert_eq!(
            img1.texture_descriptor.format,
            TextureFormat::Bc1RgbaUnormSrgb
        );
        assert_eq!(img1.texture_descriptor.mip_level_count, 2);
        assert_eq!(img1.asset_usage, RenderAssetUsages::RENDER_WORLD);

        let mut bc3 = dds_header(4, 4, b"DXT5", 1);
        bc3.extend_from_slice(&[0x22u8; 16]);
        let img3 = image(&bc3).expect("BC3 loads");
        assert_eq!(
            img3.texture_descriptor.format,
            TextureFormat::Bc3RgbaUnormSrgb
        );
        assert_eq!(img3.texture_descriptor.mip_level_count, 1);
        assert_eq!(img3.asset_usage, RenderAssetUsages::RENDER_WORLD);
    }

    #[test]
    fn bc5_uses_compressed_image_with_render_world() {
        let mut bc5 = dds_header(4, 4, b"ATI2", 1);
        bc5.extend_from_slice(&[0u8; 16]);
        let img = image(&bc5).expect("BC5 loads via compressed_image");
        assert_eq!(img.texture_descriptor.format, TextureFormat::Bc5RgUnorm);
        assert_eq!(img.asset_usage, RenderAssetUsages::RENDER_WORLD);
    }
}
