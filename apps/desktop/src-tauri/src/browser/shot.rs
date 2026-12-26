//! 웹뷰 사진의 CSS 좌표 자르기와 PNG 축소.
use std::io::Cursor;

use base64::{Engine, engine::general_purpose::STANDARD};
use serde::Serialize;

use crate::error::{AppError, AppResult};

#[derive(Serialize)]
pub struct Shot {
    pub base64: String,
    pub width: u32,
    pub height: u32,
}

/// 원본을 CSS 크기로 줄인 뒤 CSS 영역을 잘라 최근접 이웃으로 축소한다.
fn crop_resize(
    rgba: &[u8],
    width: u32,
    height: u32,
    region: Option<[f64; 4]>,
    scale: f64,
    css_width: f64,
) -> AppResult<(Vec<u8>, u32, u32)> {
    if !scale.is_finite() || !(0.1..=1.0).contains(&scale) {
        return Err(AppError::invalid("사진 배율은 0.1에서 1 사이여야 한다"));
    }
    let size = (width as usize)
        .checked_mul(height as usize)
        .and_then(|v| v.checked_mul(4));
    if width == 0 || height == 0 || size != Some(rgba.len()) {
        return Err(AppError::invalid("사진 크기가 올바르지 않다"));
    }
    if !css_width.is_finite() || css_width <= 0.0 {
        return Err(AppError::invalid("페이지 폭이 올바르지 않다"));
    }
    let css_height = (height as f64 * css_width / width as f64).round().max(1.0) as u32;
    let css_width = css_width.round().max(1.0) as u32;
    let [x0, y0, x1, y1] = region.unwrap_or([0.0, 0.0, css_width as f64, css_height as f64]);
    if ![x0, y0, x1, y1].iter().all(|v| v.is_finite()) || x1 <= x0 || y1 <= y0 {
        return Err(AppError::invalid("사진 영역이 올바르지 않다"));
    }
    let left = x0.floor().clamp(0.0, css_width as f64) as u32;
    let top = y0.floor().clamp(0.0, css_height as f64) as u32;
    let right = x1.ceil().clamp(0.0, css_width as f64) as u32;
    let bottom = y1.ceil().clamp(0.0, css_height as f64) as u32;
    if left >= right || top >= bottom {
        return Err(AppError::invalid("사진 영역이 비어 있다"));
    }
    let crop_w = right - left;
    let crop_h = bottom - top;
    let out_w = ((crop_w as f64 * scale).round() as u32).max(1);
    let out_h = ((crop_h as f64 * scale).round() as u32).max(1);
    let mut out = vec![0; out_w as usize * out_h as usize * 4];
    for y in 0..out_h {
        for x in 0..out_w {
            let css_x = left + (x as u64 * crop_w as u64 / out_w as u64) as u32;
            let css_y = top + (y as u64 * crop_h as u64 / out_h as u64) as u32;
            let sx = (css_x as u64 * width as u64 / css_width as u64) as u32;
            let sy = (css_y as u64 * height as u64 / css_height as u64) as u32;
            let src = (sy as usize * width as usize + sx as usize) * 4;
            let dst = (y as usize * out_w as usize + x as usize) * 4;
            out[dst..dst + 4].copy_from_slice(&rgba[src..src + 4]);
        }
    }
    Ok((out, out_w, out_h))
}

pub fn process(
    base64: &str,
    region: Option<[f64; 4]>,
    scale: Option<f64>,
    css_width: f64,
) -> AppResult<Shot> {
    let bytes = STANDARD
        .decode(base64)
        .map_err(|_| AppError::invalid("사진의 base64가 올바르지 않다"))?;
    let mut decoder = png::Decoder::new(Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder
        .read_info()
        .map_err(|e| AppError::invalid(format!("PNG 읽기 실패: {e}")))?;
    let mut raw = vec![
        0;
        reader
            .output_buffer_size()
            .ok_or_else(|| AppError::invalid("사진이 너무 크다"))?
    ];
    let info = reader
        .next_frame(&mut raw)
        .map_err(|e| AppError::invalid(format!("PNG 읽기 실패: {e}")))?;
    let mut rgba = Vec::new();
    for pixel in raw[..info.buffer_size()].chunks_exact(match info.color_type {
        png::ColorType::Grayscale => 1,
        png::ColorType::GrayscaleAlpha => 2,
        png::ColorType::Rgb => 3,
        png::ColorType::Rgba => 4,
        png::ColorType::Indexed => return Err(AppError::invalid("PNG 팔레트를 풀지 못했다")),
    }) {
        match info.color_type {
            png::ColorType::Grayscale => {
                rgba.extend_from_slice(&[pixel[0], pixel[0], pixel[0], 255])
            }
            png::ColorType::GrayscaleAlpha => {
                rgba.extend_from_slice(&[pixel[0], pixel[0], pixel[0], pixel[1]])
            }
            png::ColorType::Rgb => rgba.extend_from_slice(&[pixel[0], pixel[1], pixel[2], 255]),
            png::ColorType::Rgba => rgba.extend_from_slice(pixel),
            png::ColorType::Indexed => unreachable!(),
        }
    }
    let (rgba, width, height) = crop_resize(
        &rgba,
        info.width,
        info.height,
        region,
        scale.unwrap_or(1.0),
        css_width,
    )?;
    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, width, height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder
            .write_header()
            .map_err(|e| AppError::invalid(format!("PNG 쓰기 실패: {e}")))?;
        writer
            .write_image_data(&rgba)
            .map_err(|e| AppError::invalid(format!("PNG 쓰기 실패: {e}")))?;
    }
    Ok(Shot {
        base64: STANDARD.encode(out),
        width,
        height,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    // 잡는 결함: 원본 픽셀 크기를 그대로 남기거나 늘 2배로 찍혔다고 보아(1배로 그린 페이지, 레티나가 아닌 모니터) 클릭 좌표와 달라진다.
    #[test]
    fn screenshot_dimensions_are_css_pixels() {
        let pixels = vec![255; 940 * 1620 * 4];
        let (_, w, h) = crop_resize(&pixels, 940, 1620, None, 1.0, 470.0).unwrap();
        assert_eq!((w, h), (470, 810));
        let (_, w, h) = crop_resize(&pixels, 940, 1620, None, 1.0, 940.0).unwrap();
        assert_eq!((w, h), (940, 1620));
        let (_, w, h) = crop_resize(
            &pixels,
            940,
            1620,
            Some([100.0, 100.0, 200.0, 200.0]),
            0.5,
            470.0,
        )
        .unwrap();
        assert_eq!((w, h), (50, 50));
    }

    // 잡는 결함: CSS 좌표를 원본 픽셀로 바꾸지 않아 잘못된 부분이 잘리거나 축소가 잘못된다.
    #[test]
    fn crops_css_coordinates_and_resizes() {
        let pixels: Vec<u8> = (0..16u8).flat_map(|v| [v, 0, 0, 255]).collect();
        let (out, w, h) = crop_resize(&pixels, 4, 4, Some([1.0, 0.0, 2.0, 2.0]), 1.0, 2.0).unwrap();
        assert_eq!((w, h), (1, 2));
        assert_eq!(out, vec![2, 0, 0, 255, 10, 0, 0, 255]);
    }

    // 잡는 결함: 화면 밖 영역을 경계에 맞추지 않거나 겹치지 않는 영역을 사진으로 낸다.
    #[test]
    fn clips_region_and_rejects_empty() {
        let pixels = vec![255; 4 * 4 * 4];
        let (_, w, h) = crop_resize(&pixels, 4, 4, Some([-1.0, -1.0, 1.0, 1.0]), 1.0, 2.0).unwrap();
        assert_eq!((w, h), (1, 1));
        assert!(crop_resize(&pixels, 4, 4, Some([3.0, 3.0, 4.0, 4.0]), 1.0, 2.0).is_err());
    }

    // 잡는 결함: 허용 범위 밖 배율을 받아 사진을 잘못 만들거나 비정상 크기를 할당한다.
    #[test]
    fn rejects_scale_outside_range() {
        let pixels = [0; 16];
        assert!(crop_resize(&pixels, 2, 2, None, 0.09, 1.0).is_err());
        assert!(crop_resize(&pixels, 2, 2, None, 1.01, 1.0).is_err());
    }

    // 잡는 결함: PNG의 회색·알파 채널을 RGBA로 옮길 때 밝기나 투명도를 잃는다.
    #[test]
    fn png_round_trip_preserves_gray_and_alpha() {
        let mut input = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut input, 4, 2);
            enc.set_color(png::ColorType::GrayscaleAlpha);
            enc.set_depth(png::BitDepth::Eight);
            let mut writer = enc.write_header().unwrap();
            writer
                .write_image_data(&[
                    10, 20, 10, 20, 30, 40, 30, 40, 10, 20, 10, 20, 30, 40, 30, 40,
                ])
                .unwrap();
        }
        let shot = process(&STANDARD.encode(input), None, None, 2.0).unwrap();
        assert_eq!((shot.width, shot.height), (2, 1));
        let output = STANDARD.decode(shot.base64).unwrap();
        let mut reader = png::Decoder::new(Cursor::new(output)).read_info().unwrap();
        let mut buf = vec![0; reader.output_buffer_size().unwrap()];
        let frame = reader.next_frame(&mut buf).unwrap();
        assert_eq!(
            &buf[..frame.buffer_size()],
            &[10, 10, 10, 20, 30, 30, 30, 40]
        );
    }
}
