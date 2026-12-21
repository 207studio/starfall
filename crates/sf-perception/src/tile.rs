use crate::change_gate::{PixelFormat, Pixels};
use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use image::{Rgb, RgbImage, codecs::jpeg::JpegEncoder};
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
    let (jpeg, rect, _) = encode_sized(pixels, crop, max_edge, quality)?;
    Ok((jpeg, rect))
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

#[allow(clippy::too_many_arguments)]
pub fn encode_zoomed_crop(
    bytes: &[u8],
    width: u32,
    height: u32,
    bytes_per_row: usize,
    format: PixelFormat,
    crop: Rect,
    max_edge: u32,
    quality: u8,
) -> Result<(String, Rect, [u32; 2])> {
    let pixels =
        Pixels::new(bytes, width, height, bytes_per_row, format).context("invalid frame layout")?;
    ensure!(max_edge > 0, "max_edge must be positive");
    let rect = clip_crop(pixels, crop)?;
    let edge = rect.w.max(rect.h);
    if edge >= max_edge {
        return encode_sized(pixels, rect, max_edge, quality);
    }
    let target_edge = edge.saturating_mul(4).min(max_edge);
    let out_w = ((rect.w as u64 * target_edge as u64) / edge as u64).max(1) as u32;
    let out_h = ((rect.h as u64 * target_edge as u64) / edge as u64).max(1) as u32;
    ensure!(
        out_w <= u16::MAX as u32 && out_h <= u16::MAX as u32,
        "JPEG dimensions exceed 65535"
    );
    let base_x = rect.x as u32;
    let base_y = rect.y as u32;
    let max_sx = (rect.w - 1) as f64;
    let max_sy = (rect.h - 1) as f64;
    let image = RgbImage::from_fn(out_w, out_h, |x, y| {
        let src_x = ((x as f64 + 0.5) * rect.w as f64 / out_w as f64 - 0.5).clamp(0.0, max_sx);
        let src_y = ((y as f64 + 0.5) * rect.h as f64 / out_h as f64 - 0.5).clamp(0.0, max_sy);
        let x0 = src_x.floor() as u32;
        let y0 = src_y.floor() as u32;
        let x1 = (x0 + 1).min(rect.w - 1);
        let y1 = (y0 + 1).min(rect.h - 1);
        let fx = src_x - x0 as f64;
        let fy = src_y - y0 as f64;
        let c00 = pixels.rgb(base_x + x0, base_y + y0);
        let c10 = pixels.rgb(base_x + x1, base_y + y0);
        let c01 = pixels.rgb(base_x + x0, base_y + y1);
        let c11 = pixels.rgb(base_x + x1, base_y + y1);
        let blend = |ch: usize| {
            let top = c00[ch] as f64 * (1.0 - fx) + c10[ch] as f64 * fx;
            let bot = c01[ch] as f64 * (1.0 - fx) + c11[ch] as f64 * fx;
            (top * (1.0 - fy) + bot * fy).round().clamp(0.0, 255.0) as u8
        };
        Rgb([blend(0), blend(1), blend(2)])
    });
    let b64 = encode_jpeg_b64(&image, quality)?;
    Ok((b64, rect, [out_w, out_h]))
}

fn clip_crop(pixels: Pixels<'_>, crop: Rect) -> Result<Rect> {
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
    Ok(Rect::new(
        left,
        top,
        (right - left) as u32,
        (bottom - top) as u32,
    ))
}

fn copy_1x1<const R: usize, const B: usize>(pixels: Pixels<'_>, rect: Rect, out: &mut [u8]) {
    let bytes = pixels.bytes;
    let stride = pixels.stride;
    let base_x_bytes = rect.x as usize * 4;
    let base_y = rect.y as usize;
    let src_row_bytes = rect.w as usize * 4;
    let out_row_bytes = rect.w as usize * 3;
    let rows = rect.h as usize;
    let mut y = 0;
    while y < rows {
        let src_off = (base_y + y) * stride + base_x_bytes;
        let (src, _) = bytes[src_off..src_off + src_row_bytes].as_chunks::<4>();
        let dst_off = y * out_row_bytes;
        let (dst, _) = out[dst_off..dst_off + out_row_bytes].as_chunks_mut::<3>();
        let len = dst.len();
        let mut i = 0;
        while i < len {
            let p = src[i];
            dst[i] = [p[R], p[1], p[B]];
            i += 1;
        }
        y += 1;
    }
}

fn downscale_2x2<const R: usize, const B: usize>(
    pixels: Pixels<'_>,
    rect: Rect,
    out_w: u32,
    out_h: u32,
    out: &mut [u8],
) {
    let bytes = pixels.bytes;
    let stride = pixels.stride;
    let base_x_bytes = rect.x as usize * 4;
    let base_y = rect.y as usize;
    let src_row_bytes = rect.w as usize * 4;
    let out_row_bytes = out_w as usize * 3;
    let oh = out_h as usize;
    let mut y = 0;
    while y < oh {
        let r0_off = (base_y + y * 2) * stride + base_x_bytes;
        let r1_off = (base_y + y * 2 + 1) * stride + base_x_bytes;
        let (row0, _) = bytes[r0_off..r0_off + src_row_bytes].as_chunks::<8>();
        let (row1, _) = bytes[r1_off..r1_off + src_row_bytes].as_chunks::<8>();
        let dst_off = y * out_row_bytes;
        let (dst, _) = out[dst_off..dst_off + out_row_bytes].as_chunks_mut::<3>();
        let len = dst.len();
        let mut i = 0;
        while i < len {
            let a = row0[i];
            let c = row1[i];
            let r = a[R] as u32 + a[R + 4] as u32 + c[R] as u32 + c[R + 4] as u32;
            let g = a[1] as u32 + a[5] as u32 + c[1] as u32 + c[5] as u32;
            let b = a[B] as u32 + a[B + 4] as u32 + c[B] as u32 + c[B + 4] as u32;
            dst[i] = [
                ((r + 2) >> 2) as u8,
                ((g + 2) >> 2) as u8,
                ((b + 2) >> 2) as u8,
            ];
            i += 1;
        }
        y += 1;
    }
}

fn downscale_box<const R: usize, const B: usize>(
    pixels: Pixels<'_>,
    rect: Rect,
    out_w: u32,
    out_h: u32,
    out: &mut [u8],
) {
    let bytes = pixels.bytes;
    let stride = pixels.stride;
    let base_x_bytes = rect.x as usize * 4;
    let base_y = rect.y as usize;
    let rw = rect.w as u64;
    let rh = rect.h as u64;
    let ow = out_w as usize;
    let oh = out_h as usize;
    let ow64 = out_w as u64;
    let oh64 = out_h as u64;
    let src_row_bytes = rect.w as usize * 4;
    let out_row_bytes = ow * 3;

    let mut x_ranges = Vec::with_capacity(ow);
    let mut x = 0u64;
    while x < ow64 {
        let sx0 = (x * rw / ow64) as usize;
        let sx1 = (((x + 1) * rw) / ow64).max(sx0 as u64 + 1).min(rw) as usize;
        x_ranges.push((sx0, sx1));
        x += 1;
    }
    let x_ranges = x_ranges.as_slice();

    let mut rows: Vec<&[[u8; 4]]> = Vec::new();
    let mut y = 0usize;
    while y < oh {
        let sy0 = (y as u64 * rh / oh64) as usize;
        let sy1 = (((y as u64 + 1) * rh) / oh64).max(sy0 as u64 + 1).min(rh) as usize;
        let sy_count = (sy1 - sy0) as u32;
        rows.clear();
        let mut sy = sy0;
        while sy < sy1 {
            let row_off = (base_y + sy) * stride + base_x_bytes;
            rows.push(bytes[row_off..row_off + src_row_bytes].as_chunks::<4>().0);
            sy += 1;
        }
        let rows_slice = rows.as_slice();
        let rows_len = rows_slice.len();
        let dst_off = y * out_row_bytes;
        let (dst, _) = out[dst_off..dst_off + out_row_bytes].as_chunks_mut::<3>();
        let mut xi = 0;
        while xi < ow {
            let (sx0, sx1) = x_ranges[xi];
            let mut r = 0u32;
            let mut g = 0u32;
            let mut b = 0u32;
            let mut ri = 0;
            while ri < rows_len {
                let row = rows_slice[ri];
                let mut sx = sx0;
                while sx < sx1 {
                    let p = row[sx];
                    r += p[R] as u32;
                    g += p[1] as u32;
                    b += p[B] as u32;
                    sx += 1;
                }
                ri += 1;
            }
            let count = (sx1 - sx0) as u32 * sy_count;
            let half = count >> 1;
            dst[xi] = [
                ((r + half) / count) as u8,
                ((g + half) / count) as u8,
                ((b + half) / count) as u8,
            ];
            xi += 1;
        }
        y += 1;
    }
}

fn crop_and_downscale_rgb<const R: usize, const B: usize>(
    pixels: Pixels<'_>,
    rect: Rect,
    out_w: u32,
    out_h: u32,
) -> Vec<u8> {
    let mut out = vec![0u8; out_w as usize * out_h as usize * 3];
    if out_w == rect.w && out_h == rect.h {
        copy_1x1::<R, B>(pixels, rect, &mut out);
    } else if rect.w == out_w * 2 && rect.h == out_h * 2 {
        downscale_2x2::<R, B>(pixels, rect, out_w, out_h, &mut out);
    } else {
        downscale_box::<R, B>(pixels, rect, out_w, out_h, &mut out);
    }
    out
}

pub(crate) fn crop_and_downscale(
    pixels: Pixels<'_>,
    crop: Rect,
    max_edge: u32,
) -> Result<(RgbImage, Rect)> {
    ensure!(max_edge > 0, "max_edge must be positive");
    let rect = clip_crop(pixels, crop)?;
    let edge = rect.w.max(rect.h);
    let (out_w, out_h) = if edge > max_edge {
        let scaled = |n: u32| ((n as u64 * max_edge as u64) / edge as u64).max(1) as u32;
        (scaled(rect.w), scaled(rect.h))
    } else {
        (rect.w, rect.h)
    };
    ensure!(
        out_w <= u16::MAX as u32 && out_h <= u16::MAX as u32,
        "JPEG dimensions exceed 65535"
    );
    let out = match pixels.format() {
        PixelFormat::Bgra => crop_and_downscale_rgb::<2, 0>(pixels, rect, out_w, out_h),
        PixelFormat::Rgba => crop_and_downscale_rgb::<0, 2>(pixels, rect, out_w, out_h),
    };
    let image = RgbImage::from_raw(out_w, out_h, out).context("failed to build RGB image")?;
    Ok((image, rect))
}

pub(crate) fn encode_jpeg_b64(image: &RgbImage, quality: u8) -> Result<String> {
    let mut jpeg = Vec::new();
    JpegEncoder::new_with_quality(&mut jpeg, quality).encode_image(image)?;
    Ok(STANDARD.encode(jpeg))
}

pub(crate) fn encode_sized(
    pixels: Pixels<'_>,
    crop: Rect,
    max_edge: u32,
    quality: u8,
) -> Result<(String, Rect, [u32; 2])> {
    let (image, rect) = crop_and_downscale(pixels, crop, max_edge)?;
    let size = [image.width(), image.height()];
    let b64 = encode_jpeg_b64(&image, quality)?;
    Ok((b64, rect, size))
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

    #[test]
    fn single_pass_downscale_averages_blocks_and_reports_encoded_size() {
        let (w, h) = (16u32, 8u32);
        let stride = (w * 4) as usize;
        let mut bytes = vec![0u8; stride * h as usize];
        for y in 0..h {
            for x in 0..w {
                let off = y as usize * stride + x as usize * 4;
                let px = if x < 8 {
                    [200, 100, 40, 255]
                } else {
                    [40, 200, 100, 255]
                };
                bytes[off..off + 4].copy_from_slice(&px);
            }
        }
        let pixels = Pixels::new(&bytes, w, h, stride, PixelFormat::Rgba).unwrap();
        let (jpeg_1x, rect_1x, size_1x) =
            encode_sized(pixels, Rect::new(0, 0, w, h), 32, 95).unwrap();
        assert_eq!(rect_1x, Rect::new(0, 0, 16, 8));
        assert_eq!(size_1x, [16, 8]);
        let dec_1x = image::load_from_memory(&STANDARD.decode(jpeg_1x).unwrap())
            .unwrap()
            .to_rgb8();
        assert_eq!(dec_1x.dimensions(), (16, 8));

        let (jpeg_half, rect_half, size_half) =
            encode_sized(pixels, Rect::new(0, 0, w, h), 8, 95).unwrap();
        assert_eq!(rect_half, Rect::new(0, 0, 16, 8));
        assert_eq!(size_half, [8, 4]);
        let dec_half = image::load_from_memory(&STANDARD.decode(jpeg_half).unwrap())
            .unwrap()
            .to_rgb8();
        assert_eq!(dec_half.dimensions(), (8, 4));
        let left_px = dec_half.get_pixel(1, 2).0;
        let right_px = dec_half.get_pixel(6, 2).0;
        assert!(left_px[0] > 180 && left_px[1] < 120);
        assert!(right_px[1] > 180 && right_px[0] < 70);
    }

    #[test]
    fn zoomed_crop_upscales_small_regions_capped_and_downscales_large() {
        let (w, h) = (800u32, 600u32);
        let stride = (w * 4) as usize;
        let mut bytes = vec![0u8; stride * h as usize];
        for px in bytes.as_chunks_mut::<4>().0 {
            *px = [30, 180, 220, 255];
        }
        let (jpeg_small, rect_small, size_small) = encode_zoomed_crop(
            &bytes,
            w,
            h,
            stride,
            PixelFormat::Bgra,
            Rect::new(100, 100, 100, 80),
            640,
            90,
        )
        .unwrap();
        assert_eq!(rect_small, Rect::new(100, 100, 100, 80));
        assert_eq!(size_small, [400, 320]);
        let img = image::load_from_memory(&STANDARD.decode(jpeg_small).unwrap())
            .unwrap()
            .to_rgb8();
        assert_eq!(img.dimensions(), (400, 320));
        let [r, g, b] = img.get_pixel(200, 160).0;
        assert!(r > 200 && g > 160 && b < 50);

        let (_, _, size_capped) = encode_zoomed_crop(
            &bytes,
            w,
            h,
            stride,
            PixelFormat::Bgra,
            Rect::new(0, 0, 320, 200),
            640,
            85,
        )
        .unwrap();
        assert_eq!(size_capped, [640, 400]);

        let (_, rect_large, size_large) = encode_zoomed_crop(
            &bytes,
            w,
            h,
            stride,
            PixelFormat::Bgra,
            Rect::new(0, 0, 800, 600),
            640,
            85,
        )
        .unwrap();
        assert_eq!(rect_large, Rect::new(0, 0, 800, 600));
        assert_eq!(size_large, [640, 480]);
    }

    #[test]
    fn retina_2x2_and_general_downscale_match_exact_box_average_with_padding() {
        let (w, h) = (24u32, 18u32);
        let stride = (w * 4) as usize + 28;
        let mut rgba = vec![0xAAu8; stride * h as usize];
        let mut bgra = vec![0x55u8; stride * h as usize];
        for y in 0..h {
            for x in 0..w {
                let r = ((x * 11 + y * 17 + (x ^ y) * 3) % 256) as u8;
                let g = ((x * 7 + y * 23 + 19) % 256) as u8;
                let b = ((x * 29 + y * 5 + 101) % 256) as u8;
                let a = ((x + y) % 256) as u8;
                let off = y as usize * stride + x as usize * 4;
                rgba[off..off + 4].copy_from_slice(&[r, g, b, a]);
                bgra[off..off + 4].copy_from_slice(&[b, g, r, a]);
            }
        }
        let crop = Rect::new(4, 2, 16, 12);
        let reference_box = |pixels: Pixels<'_>, rect: Rect, out_w: u32, out_h: u32| -> RgbImage {
            let base_x = rect.x as u32;
            let base_y = rect.y as u32;
            RgbImage::from_fn(out_w, out_h, |x, y| {
                let sx0 = (x as u64 * rect.w as u64 / out_w as u64) as u32;
                let sx1 = (((x as u64 + 1) * rect.w as u64) / out_w as u64)
                    .max(sx0 as u64 + 1)
                    .min(rect.w as u64) as u32;
                let sy0 = (y as u64 * rect.h as u64 / out_h as u64) as u32;
                let sy1 = (((y as u64 + 1) * rect.h as u64) / out_h as u64)
                    .max(sy0 as u64 + 1)
                    .min(rect.h as u64) as u32;
                let mut r = 0u64;
                let mut g = 0u64;
                let mut b = 0u64;
                let mut count = 0u64;
                for sy in sy0..sy1 {
                    for sx in sx0..sx1 {
                        let [pr, pg, pb] = pixels.rgb(base_x + sx, base_y + sy);
                        r += pr as u64;
                        g += pg as u64;
                        b += pb as u64;
                        count += 1;
                    }
                }
                let half = count / 2;
                Rgb([
                    ((r + half) / count) as u8,
                    ((g + half) / count) as u8,
                    ((b + half) / count) as u8,
                ])
            })
        };

        let px_rgba = Pixels::new(&rgba, w, h, stride, PixelFormat::Rgba).unwrap();
        let px_bgra = Pixels::new(&bgra, w, h, stride, PixelFormat::Bgra).unwrap();

        for (max_edge, expected_dims) in [(8, (8, 6)), (5, (5, 3)), (16, (16, 12))] {
            let (img_rgba, rect_rgba) = crop_and_downscale(px_rgba, crop, max_edge).unwrap();
            let (img_bgra, rect_bgra) = crop_and_downscale(px_bgra, crop, max_edge).unwrap();
            assert_eq!(rect_rgba, crop);
            assert_eq!(rect_bgra, crop);
            assert_eq!(img_rgba.dimensions(), expected_dims);
            assert_eq!(img_bgra.dimensions(), expected_dims);
            let expected = reference_box(px_rgba, crop, expected_dims.0, expected_dims.1);
            assert_eq!(img_rgba.as_raw(), expected.as_raw());
            assert_eq!(img_bgra.as_raw(), expected.as_raw());
        }
    }
}
