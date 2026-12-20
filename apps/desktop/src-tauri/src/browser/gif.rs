//! PNG 프레임을 고정 252색 팔레트의 GIF89a 애니메이션으로 바꾼다.

#[allow(dead_code)]
pub fn encode(frames_png: &[Vec<u8>], delay_ms: u32) -> Result<Vec<u8>, String> {
    let first = frames_png
        .first()
        .ok_or_else(|| "GIF 프레임이 없습니다".to_string())?;
    let (width, height, first_pixels) = decode_png(first)?;
    if width == 0 || height == 0 || width > u16::MAX as usize || height > u16::MAX as usize {
        return Err("GIF 화면 크기가 범위를 벗어났습니다".into());
    }
    let count = width
        .checked_mul(height)
        .ok_or("GIF 화면 크기가 너무 큽니다")?;
    let mut out = Vec::with_capacity(frames_png.iter().map(Vec::len).sum::<usize>() / 2 + 1024);
    out.extend_from_slice(b"GIF89a");
    out.extend_from_slice(&(width as u16).to_le_bytes());
    out.extend_from_slice(&(height as u16).to_le_bytes());
    // 256색 전역 테이블, 8비트 색 해상도, 테이블 크기 256.
    out.extend_from_slice(&[0xF7, 0, 0]);
    for i in 0..256 {
        let r = (i / 42).min(5) * 255 / 5;
        let g = ((i / 6) % 7) * 255 / 6;
        let b = (i % 6) * 255 / 5;
        out.extend_from_slice(&[r as u8, g as u8, b as u8]);
    }
    // NETSCAPE2.0 반복 횟수 0은 무한 반복이다.
    out.extend_from_slice(&[0x21, 0xFF, 11]);
    out.extend_from_slice(b"NETSCAPE2.0");
    out.extend_from_slice(&[3, 1, 0, 0, 0]);
    let delay = (delay_ms / 10).min(u16::MAX as u32) as u16;
    for (frame_no, png) in frames_png.iter().enumerate() {
        let pixels = if frame_no == 0 {
            &first_pixels
        } else {
            // 프레임마다 캔버스만 할당하며 PNG 해독 버퍼는 한 번 만든다.
            let (fw, fh, decoded) = decode_png(png)?;
            let mut canvas = vec![0; count];
            let copy_w = width.min(fw);
            let copy_h = height.min(fh);
            for y in 0..copy_h {
                canvas[y * width..y * width + copy_w]
                    .copy_from_slice(&decoded[y * fw..y * fw + copy_w]);
            }
            write_frame(&mut out, width, height, delay, &canvas);
            continue;
        };
        write_frame(&mut out, width, height, delay, pixels);
    }
    out.push(0x3B);
    Ok(out)
}

fn decode_png(bytes: &[u8]) -> Result<(usize, usize, Vec<u8>), String> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder
        .read_info()
        .map_err(|e| format!("PNG 읽기 실패: {e}"))?;
    let size = reader
        .output_buffer_size()
        .ok_or("PNG 크기가 너무 큽니다")?;
    let mut buf = vec![0; size];
    let info = reader
        .next_frame(&mut buf)
        .map_err(|e| format!("PNG 프레임 읽기 실패: {e}"))?;
    let raw = &buf[..info.buffer_size()];
    let w = info.width as usize;
    let h = info.height as usize;
    let channels = match info.color_type {
        png::ColorType::Rgb => 3,
        png::ColorType::Rgba => 4,
        png::ColorType::Grayscale => 1,
        png::ColorType::GrayscaleAlpha => 2,
        png::ColorType::Indexed => return Err("PNG 팔레트를 풀지 못했습니다".into()),
    };
    if info.bit_depth != png::BitDepth::Eight {
        return Err("8비트 PNG만 지원합니다".into());
    }
    let mut indexed = Vec::with_capacity(w.checked_mul(h).ok_or("PNG 크기가 너무 큽니다")?);
    for p in raw.chunks_exact(channels) {
        let (r, g, b) = match channels {
            1 | 2 => (p[0], p[0], p[0]),
            _ => (p[0], p[1], p[2]),
        };
        let ri = (r as usize * 5 + 127) / 255;
        let gi = (g as usize * 6 + 127) / 255;
        let bi = (b as usize * 5 + 127) / 255;
        indexed.push((ri * 42 + gi * 6 + bi) as u8);
    }
    Ok((w, h, indexed))
}

fn write_frame(out: &mut Vec<u8>, w: usize, h: usize, delay: u16, pixels: &[u8]) {
    out.extend_from_slice(&[0x21, 0xF9, 4, 0]);
    out.extend_from_slice(&delay.to_le_bytes());
    out.extend_from_slice(&[0, 0]);
    out.push(0x2C);
    out.extend_from_slice(&[0, 0, 0, 0]);
    out.extend_from_slice(&(w as u16).to_le_bytes());
    out.extend_from_slice(&(h as u16).to_le_bytes());
    out.push(0);
    out.push(8);
    let compressed = lzw(pixels);
    for chunk in compressed.chunks(255) {
        out.push(chunk.len() as u8);
        out.extend_from_slice(chunk);
    }
    out.push(0);
}

fn lzw(data: &[u8]) -> Vec<u8> {
    use std::collections::HashMap;
    let mut out = Vec::with_capacity(data.len());
    let mut bits = 0u32;
    let mut nbits = 0;
    let emit = |code: u16, size: u8, dst: &mut Vec<u8>, bits: &mut u32, nbits: &mut u8| {
        *bits |= (code as u32) << *nbits;
        *nbits += size;
        while *nbits >= 8 {
            dst.push(*bits as u8);
            *bits >>= 8;
            *nbits -= 8;
        }
    };
    let mut dict: HashMap<(u16, u8), u16> = HashMap::with_capacity(4096);
    let (clear, end) = (256u16, 257u16);
    let (mut next, mut size) = (258u16, 9u8);
    emit(clear, size, &mut out, &mut bits, &mut nbits);
    if let Some((&first, rest)) = data.split_first() {
        let mut prefix = first as u16;
        for &symbol in rest {
            if let Some(&code) = dict.get(&(prefix, symbol)) {
                prefix = code;
                continue;
            }
            emit(prefix, size, &mut out, &mut bits, &mut nbits);
            if next < 4096 {
                dict.insert((prefix, symbol), next);
                next += 1;
                if next == (1 << size) && size < 12 {
                    size += 1;
                }
            } else {
                emit(clear, size, &mut out, &mut bits, &mut nbits);
                dict.clear();
                next = 258;
                size = 9;
            }
            prefix = symbol as u16;
        }
        emit(prefix, size, &mut out, &mut bits, &mut nbits);
    }
    emit(end, size, &mut out, &mut bits, &mut nbits);
    if nbits > 0 {
        out.push(bits as u8);
    }
    out
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    fn png(w: u32, h: u32, rgb: [u8; 3]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut enc = png::Encoder::new(&mut out, w, h);
        enc.set_color(png::ColorType::Rgb);
        enc.set_depth(png::BitDepth::Eight);
        let mut writer = enc.write_header().unwrap();
        writer
            .write_image_data(&rgb.repeat((w * h) as usize))
            .unwrap();
        drop(writer);
        out
    }

    pub(in crate::browser) fn frames(gif: &[u8]) -> Vec<(u16, Vec<u8>)> {
        let mut p = 13 + 256 * 3;
        let mut delay = 0;
        let mut found = Vec::new();
        while p < gif.len() {
            match gif[p] {
                0x21 => {
                    let label = gif[p + 1];
                    p += 2;
                    if label == 0xF9 {
                        delay = u16::from_le_bytes([gif[p + 2], gif[p + 3]]);
                        p += 6;
                    } else {
                        while gif[p] != 0 {
                            let n = gif[p] as usize;
                            p += n + 1;
                        }
                        p += 1;
                    }
                }
                0x2C => {
                    p += 10;
                    let min = gif[p];
                    p += 1;
                    let mut data = Vec::new();
                    loop {
                        let n = gif[p] as usize;
                        p += 1;
                        if n == 0 {
                            break;
                        }
                        data.extend_from_slice(&gif[p..p + n]);
                        p += n;
                    }
                    found.push((delay, decode_lzw(&data, min)));
                }
                0x3B => break,
                _ => panic!("GIF 블록 손상"),
            }
        }
        found
    }

    fn decode_lzw(data: &[u8], min: u8) -> Vec<u8> {
        let (clear, end) = (1u16 << min, (1u16 << min) + 1);
        let (mut pos, mut bit) = (0usize, 0usize);
        let (mut size, mut next) = (min + 1, end + 1);
        let mut dict: Vec<Vec<u8>> = (0..clear).map(|i| vec![i as u8]).collect();
        dict.extend([Vec::new(), Vec::new()]);
        let mut prev: Option<Vec<u8>> = None;
        let mut out = Vec::new();
        loop {
            let mut code = 0u16;
            for i in 0..size {
                code |= (((data[pos + bit / 8] >> (bit % 8)) & 1) as u16) << i;
                bit += 1;
            }
            if bit / 8 >= 1 {
                pos += bit / 8;
                bit %= 8;
            }
            if code == clear {
                dict.truncate(clear as usize);
                dict.extend([Vec::new(), Vec::new()]);
                next = end + 1;
                size = min + 1;
                prev = None;
                continue;
            }
            if code == end {
                break;
            }
            let entry = if (code as usize) < dict.len() && !dict[code as usize].is_empty() {
                dict[code as usize].clone()
            } else {
                let mut v = prev.clone().unwrap();
                v.push(v[0]);
                v
            };
            out.extend_from_slice(&entry);
            if let Some(old) = prev {
                let mut v = old;
                v.push(entry[0]);
                if dict.len() <= next as usize {
                    dict.push(v);
                } else {
                    dict[next as usize] = v;
                }
                next += 1;
                if next == 1 << size && size < 12 {
                    size += 1;
                }
            }
            prev = Some(entry);
        }
        out
    }

    #[test]
    // 잡는 결함: GIF 헤더·화면 크기·무한 반복·프레임 수·지연·종료 표식이 틀림.
    fn writes_animation_structure() {
        let gif = encode(&[png(2, 1, [255, 0, 0]), png(2, 1, [0, 0, 255])], 37).unwrap();
        assert_eq!(&gif[..6], b"GIF89a");
        assert_eq!(&gif[6..10], &[2, 0, 1, 0]);
        assert!(gif.windows(11).any(|w| w == b"NETSCAPE2.0"));
        assert_eq!(frames(&gif).len(), 2);
        assert!(frames(&gif).iter().all(|(d, _)| *d == 3));
        assert_eq!(gif.last(), Some(&0x3B));
    }

    #[test]
    // 잡는 결함: LZW 결과가 첫 단색 PNG의 양자화 팔레트 색으로 복원되지 않음.
    fn decodes_first_frame_lzw() {
        let gif = encode(&[png(3, 2, [255, 0, 0])], 20).unwrap();
        assert_eq!(frames(&gif)[0].1, vec![210; 6]);
    }

    #[test]
    // 잡는 결함: 크기가 다른 프레임을 첫 프레임 캔버스에 좌상단부터 자르거나 채우지 못함.
    fn accepts_different_frame_sizes() {
        let gif = encode(&[png(2, 2, [0, 0, 0]), png(1, 1, [255, 255, 255])], 10).unwrap();
        assert_eq!(frames(&gif)[1].1, vec![251, 0, 0, 0]);
    }

    #[test]
    // 잡는 결함: 프레임이 없는데 빈 애니메이션을 성공으로 반환함.
    fn rejects_empty_frames() {
        assert!(encode(&[], 10).is_err());
    }
}
