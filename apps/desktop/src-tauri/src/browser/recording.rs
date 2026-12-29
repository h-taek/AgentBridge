//! 브라우저 탭별 GIF 녹화 상태와 클릭 표시.
use super::gif;
use crate::error::{AppError, AppResult};
use base64::{Engine, engine::general_purpose::STANDARD};
use std::collections::VecDeque;
use std::io::Cursor;
use std::sync::atomic::{AtomicU64, Ordering};

const MAX_FRAMES: usize = 50;
const DELAY_MS: u32 = 250;
const RADIUS: i32 = 10;
const COLOR: [u8; 4] = [255, 0, 0, 255];
static NEXT_EPOCH: AtomicU64 = AtomicU64::new(1);
#[derive(Clone)]
pub struct Frame {
    pub png: Vec<u8>,
    pub click: Option<[f64; 2]>,
    pub click_scale: f64,
}
#[derive(Clone, Default)]
pub struct Recording {
    active: bool,
    epoch: u64,
    frames: VecDeque<Frame>,
}
impl Recording {
    pub fn start(&mut self) {
        self.epoch = NEXT_EPOCH.fetch_add(1, Ordering::Relaxed);
        self.active = true;
    }
    pub fn stop(&mut self) {
        self.epoch = NEXT_EPOCH.fetch_add(1, Ordering::Relaxed);
        self.active = false;
    }
    pub fn clear(&mut self) {
        self.epoch = NEXT_EPOCH.fetch_add(1, Ordering::Relaxed);
        self.active = false;
        self.frames.clear();
    }
    pub fn token(&self) -> Option<u64> {
        self.active.then_some(self.epoch)
    }
    pub fn push(&mut self, epoch: u64, frame: Frame) {
        if self.active && self.epoch == epoch {
            if self.frames.len() == MAX_FRAMES {
                self.frames.pop_front();
            }
            self.frames.push_back(frame);
        }
    }
    pub fn export(&self) -> AppResult<String> {
        if self.frames.is_empty() {
            return Err(AppError::invalid("GIF 프레임이 없다"));
        }
        let mut frames = Vec::with_capacity(self.frames.len());
        for frame in &self.frames {
            frames.push(if let Some([x, y]) = frame.click {
                mark_png(&frame.png, x * frame.click_scale, y * frame.click_scale)?
            } else {
                frame.png.clone()
            });
        }
        let gif = gif::encode(&frames, DELAY_MS).map_err(AppError::invalid)?;
        Ok(STANDARD.encode(gif))
    }
}

fn circle(rgba: &mut [u8], width: usize, height: usize, x: f64, y: f64) {
    if !x.is_finite()
        || !y.is_finite()
        || x < -(RADIUS as f64)
        || y < -(RADIUS as f64)
        || x > width as f64 + RADIUS as f64
        || y > height as f64 + RADIUS as f64
    {
        return;
    }
    let cx = x.round() as i64;
    let cy = y.round() as i64;
    for dy in -RADIUS..=RADIUS {
        for dx in -RADIUS..=RADIUS {
            let d = dx * dx + dy * dy;
            if !((RADIUS - 2) * (RADIUS - 2)..=RADIUS * RADIUS).contains(&d) {
                continue;
            }
            let px = cx + i64::from(dx);
            let py = cy + i64::from(dy);
            if px >= 0 && py >= 0 && px < width as i64 && py < height as i64 {
                let i = (py as usize * width + px as usize) * 4;
                rgba[i..i + 4].copy_from_slice(&COLOR);
            }
        }
    }
}
fn mark_png(png: &[u8], x: f64, y: f64) -> AppResult<Vec<u8>> {
    let mut reader = png::Decoder::new(Cursor::new(png))
        .read_info()
        .map_err(|e| AppError::invalid(e.to_string()))?;
    let mut rgba = vec![
        0;
        reader
            .output_buffer_size()
            .ok_or_else(|| AppError::invalid("사진이 너무 크다"))?
    ];
    let info = reader
        .next_frame(&mut rgba)
        .map_err(|e| AppError::invalid(e.to_string()))?;
    if info.color_type != png::ColorType::Rgba || info.bit_depth != png::BitDepth::Eight {
        return Err(AppError::invalid("GIF 사진 형식이 올바르지 않다"));
    }
    circle(&mut rgba, info.width as usize, info.height as usize, x, y);
    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, info.width, info.height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder
            .write_header()
            .and_then(|mut w| w.write_image_data(&rgba))
            .map_err(|e| AppError::invalid(e.to_string()))?;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn frame(n: u8) -> Frame {
        Frame {
            png: vec![n],
            click: None,
            click_scale: 0.5,
        }
    }
    // 잡는 결함: 녹화하지 않을 때 프레임을 모으거나 50장을 넘겨 오래된 프레임이 남는다.
    #[test]
    fn collects_only_recording_and_keeps_newest_fifty() {
        let mut r = Recording::default();
        r.push(0, frame(99));
        assert!(r.frames.is_empty());
        r.start();
        let token = r.token().unwrap();
        for n in 0..51 {
            r.push(token, frame(n));
        }
        assert_eq!(r.frames.len(), 50);
        assert_eq!(r.frames.front().unwrap().png, vec![1]);
        r.stop();
        r.push(token, frame(99));
        assert_eq!(r.frames.back().unwrap().png, vec![50]);
        r.start();
        let token = r.token().unwrap();
        r.clear();
        r.push(token, frame(99));
        assert!(r.frames.is_empty());
        assert!(r.token().is_none());
    }
    // 잡는 결함: 녹화된 사진이 없어도 빈 GIF를 성공으로 돌려준다.
    #[test]
    fn empty_export_fails() {
        assert!(Recording::default().export().is_err());
    }
    // 잡는 결함: 닫힌 탭에서 늦게 끝난 사진이 같은 id로 다시 열린 탭의 녹화에 섞인다.
    #[test]
    fn stale_frame_is_not_added_after_reopen() {
        let mut old = Recording::default();
        old.start();
        let old_token = old.token().unwrap();
        let mut reopened = Recording::default();
        reopened.start();
        reopened.push(old_token, frame(1));
        assert!(reopened.frames.is_empty());
    }
    // 잡는 결함: 클릭 원이 중심이 아닌 좌표에 표시되거나 내부를 덮는다.
    #[test]
    fn circle_marks_the_expected_pixels() {
        let mut pixels = vec![255; 25 * 25 * 4];
        circle(&mut pixels, 25, 25, 12.0, 12.0);
        assert_eq!(&pixels[(12 * 25 + 22) * 4..(12 * 25 + 22) * 4 + 4], &COLOR);
        assert_eq!(
            &pixels[(12 * 25 + 12) * 4..(12 * 25 + 12) * 4 + 4],
            &[255, 255, 255, 255]
        );
    }
    // 잡는 결함: 첫 클릭 사진을 내보낸 GIF에서 CSS 좌표와 축소 배율이 어긋나 빨간 원이 사라진다.
    #[test]
    fn exported_first_frame_contains_click_circle() {
        let mut input = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut input, 120, 120);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            enc.write_header()
                .unwrap()
                .write_image_data(&vec![255; 120 * 120 * 4])
                .unwrap();
        }
        let png =
            super::super::shot::process(&STANDARD.encode(input), None, Some(0.5), 60.0).unwrap();
        assert_eq!((png.width, png.height), (30, 30));
        let mut r = Recording::default();
        r.start();
        r.push(
            r.token().unwrap(),
            Frame {
                png: STANDARD.decode(png.base64).unwrap(),
                click: Some([30.0, 30.0]),
                click_scale: 0.5,
            },
        );
        let gif = STANDARD.decode(r.export().unwrap()).unwrap();
        let frames = super::super::gif::tests::frames(&gif);
        assert_eq!(frames.len(), 1);
        assert_eq!(frames[0].1[15 * 30 + 25], 210);
    }
}
