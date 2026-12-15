use crate::change_gate::{PixelFormat, Pixels};
use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use image::{Rgb, RgbImage, codecs::jpeg::JpegEncoder, imageops};
use sf_protocol::Rect;

#[allow(clippy::too_many_arguments)]
pub fn encode_dirty_tile(
    bytes: &[u8],
    width: u32,
    height: u32,
    bytes_per_row: usize,
    format: PixelFormat,
    crop: Rect,
    max_edge: u32,
    quality: u8,
) -> Result<(String, Rect)> {
    let pixels =
        Pixels::new(bytes, width, height, bytes_per_row, format).context("invalid frame layout")?;
    encode(pixels, crop, max_edge, quality)
}

pub fn encode_full_keyframe(
    bytes: &[u8],
    width: u32,
    height: u32,
    bytes_per_row: usize,
    format: PixelFormat,
    max_edge: u32,
    quality: u8,
) -> Result<(String, Rect)> {
    encode_dirty_tile(
        bytes,
        width,
        height,
        bytes_per_row,
        format,
        Rect::new(0, 0, width, height),
        max_edge,
        quality,
    )
}

pub(crate) fn encode(
    pixels: Pixels<'_>,
    crop: Rect,
    max_edge: u32,
    quality: u8,
) -> Result<(String, Rect)> {
    ensure!(max_edge > 0, "max_edge must be positive");
    let left = crop.x.max(0);
    let top = crop.y.max(0);
    let right = crop
        .x
        .saturating_add_unsigned(crop.w)
        .min(pixels.width as i32);
    let bottom = crop
        .y
        .saturating_add_unsigned(crop.h)
        .min(pixels.height as i32);
    ensure!(left < right && top < bottom, "empty frame intersection");
    let rect = Rect::new(left, top, (right - left) as u32, (bottom - top) as u32);
    let edge = rect.w.max(rect.h);
    ensure!(
        edge.min(max_edge) <= u16::MAX as u32,
        "JPEG dimensions exceed 65535"
    );
    let rgb = RgbImage::from_fn(rect.w, rect.h, |x, y| {
        Rgb(pixels.rgb(left as u32 + x, top as u32 + y))
    });
    let image = if edge > max_edge {
        let scaled = |n: u32| ((n as u64 * max_edge as u64) / edge as u64).max(1) as u32;
        imageops::thumbnail(&rgb, scaled(rect.w), scaled(rect.h))
    } else {
        rgb
    };
    let mut jpeg = Vec::new();
    JpegEncoder::new_with_quality(&mut jpeg, quality).encode_image(&image)?;
    Ok((STANDARD.encode(jpeg), rect))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clipped_bgra_crop_keeps_source_bounds_and_rgb_order_when_scaled() {
        let mut bytes = [0; 40 * 8];
        for row in bytes.as_chunks_mut::<40>().0 {
            for pixel in row[..32].as_chunks_mut::<4>().0 {
                *pixel = [10, 20, 240, 255];
            }
        }
        let (jpeg, bounds) = encode_dirty_tile(
            &bytes,
            8,
            8,
            40,
            PixelFormat::Bgra,
            Rect::new(-2, 6, 6, 8),
            2,
            95,
        )
        .unwrap();
        assert_eq!(bounds, Rect::new(0, 6, 4, 2));
        let rgb = image::load_from_memory(&STANDARD.decode(jpeg).unwrap())
            .unwrap()
            .to_rgb8();
        assert_eq!(rgb.dimensions(), (2, 1));
        let [r, g, b] = rgb.get_pixel(0, 0).0;
        assert!(r > 220 && g < 35 && b < 25);
    }

    #[test]
    fn invalid_layout_and_empty_intersection_return_errors() {
        let rgba = PixelFormat::Rgba;
        assert!(encode_full_keyframe(&[0; 15], 2, 2, 8, rgba, 16, 75).is_err());
        assert!(encode_full_keyframe(&[0; 16], 2, 2, 7, rgba, 16, 75).is_err());
        assert!(encode_full_keyframe(&[0; 16], 2, 2, 8, rgba, 0, 75).is_err());
        assert!(
            encode_dirty_tile(
                &[0; 16],
                2,
                2,
                8,
                rgba,
                Rect::new(i32::MAX, 0, u32::MAX, 1),
                16,
                75
            )
            .is_err()
        );
    }
}
