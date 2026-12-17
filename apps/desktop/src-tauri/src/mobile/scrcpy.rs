//! scrcpy 서버(v2.4, Genymobile, Apache-2.0) 쓰기: 내려받기, 기기에 올릴 명령, 영상 스트림 파서. Orca의
//! `scrcpy-server-download.ts`·`scrcpy-server-deploy.ts`·`scrcpy-video-frame-parser.ts`와 같은 방식이다.
//!
//! 서버 파일(`scrcpy-server-v2.4`)은 번들하지 않고 처음 쓸 때 GitHub 릴리스에서 받아 앱 데이터 폴더에 버전을 못 박아 둔다.
//! 받은 파일의 SHA-256은 릴리스가 함께 올린 `SHA256SUMS.txt`(v2.4)의 값과 대조한다. 맞지 않으면 쓰지 않고 지운다.

use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use crate::error::{AppError, AppResult, IO};

pub const VERSION: &str = "2.4";
pub const DEVICE_JAR: &str = "/data/local/tmp/scrcpy-server.jar";
/// `https://github.com/Genymobile/scrcpy/releases/download/v2.4/SHA256SUMS.txt`의 `scrcpy-server-v2.4` 줄.
pub const SERVER_SHA256: &str = "93c272b7438605c055e127f7444064ed78fa9ca49f81156777fd201e79ce7ba3";
const DOWNLOAD_URL: &str =
    "https://github.com/Genymobile/scrcpy/releases/download/v2.4/scrcpy-server-v2.4";

pub fn jar_path(data_dir: &Path) -> PathBuf {
    data_dir
        .join("scrcpy")
        .join(format!("scrcpy-server-v{VERSION}.jar"))
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// 서버 파일을 준비한다. 이미 받아 둔 것이 해시와 맞으면 그대로 쓰고, 아니면 `fetch`(도착 경로를 받아 거기에 쓴다)로 받아
/// 해시가 맞을 때만 제자리에 둔다. 앱은 `fetch`에 `curl`을 넣고 시험은 가짜를 넣는다.
pub fn ensure_jar_with(
    data_dir: &Path,
    expected_sha256: &str,
    fetch: impl FnOnce(&Path) -> AppResult<()>,
) -> AppResult<PathBuf> {
    let path = jar_path(data_dir);
    if std::fs::read(&path).is_ok_and(|b| sha256_hex(&b) == expected_sha256) {
        return Ok(path);
    }
    // 해시가 안 맞는 옛 파일은 믿지 않는다.
    let _ = std::fs::remove_file(&path);
    std::fs::create_dir_all(path.parent().expect("jar path has a parent"))?;
    let partial = path.with_extension("jar.download");
    let _ = std::fs::remove_file(&partial);
    let result = fetch(&partial).and_then(|()| {
        let bytes = std::fs::read(&partial)?;
        if sha256_hex(&bytes) != expected_sha256 {
            return Err(AppError::new(
                IO,
                "내려받은 scrcpy 서버 파일의 해시가 공식 값과 다르다",
            ));
        }
        std::fs::rename(&partial, &path)?;
        Ok(())
    });
    let _ = std::fs::remove_file(&partial);
    result.map(|()| path)
}

/// 시스템 `curl`로 받는다(https만, 리다이렉트 따라감, 60초 시한).
pub fn curl_fetch(dest: &Path) -> AppResult<()> {
    let out = std::process::Command::new("/usr/bin/curl")
        .args([
            "--fail",
            "--silent",
            "--show-error",
            "--location",
            "--proto",
            "=https",
            "--max-time",
            "60",
            "--output",
        ])
        .arg(dest)
        .arg(DOWNLOAD_URL)
        .output()?;
    if out.status.success() {
        return Ok(());
    }
    let text = String::from_utf8_lossy(&out.stderr).trim().to_string();
    Err(AppError::new(
        IO,
        if text.is_empty() {
            "scrcpy 서버를 내려받지 못했다".to_string()
        } else {
            text
        },
    ))
}

pub async fn ensure_jar(data_dir: PathBuf) -> AppResult<PathBuf> {
    tokio::task::spawn_blocking(move || ensure_jar_with(&data_dir, SERVER_SHA256, curl_fetch))
        .await
        .map_err(|e| AppError::new(IO, e.to_string()))?
}

/// 서버 실행 인자(`adb shell` 뒤). 화면만 받으므로 `control=false`, 음성도 받지 않는다.
pub fn server_args(scid: &str, max_size: u32) -> Vec<String> {
    let mut args = vec![
        format!("CLASSPATH={DEVICE_JAR}"),
        "app_process".into(),
        "/".into(),
        "com.genymobile.scrcpy.Server".into(),
        VERSION.into(),
    ];
    args.extend([
        format!("scid={scid}"),
        "log_level=info".into(),
        "tunnel_forward=true".into(),
        "audio=false".into(),
        "control=false".into(),
        "cleanup=true".into(),
        "video_codec=h264".into(),
        format!("max_size={max_size}"),
    ]);
    args
}

/// 파서가 내는 것.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Packet {
    Meta {
        codec: String,
        width: u32,
        height: u32,
    },
    /// `config`: SPS/PPS(Annex-B). `key`: IDR 화면.
    Frame {
        config: bool,
        key: bool,
        data: Vec<u8>,
    },
}

const HEADER: usize = 1 + 64;
const META: usize = 12;
const FRAME_HEADER: usize = 12;
const MAX_FRAME: usize = 16 * 1024 * 1024;
const CONFIG_FLAG: u64 = 1 << 63;
const KEY_FLAG: u64 = 1 << 62;

#[derive(Debug, Default)]
pub struct StreamParser {
    buf: Vec<u8>,
    stage: Stage,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum Stage {
    #[default]
    Header,
    Meta,
    Frames,
}

impl StreamParser {
    /// 받은 바이트를 넣고, 완성된 패킷을 순서대로 돌려준다. 프레임 크기가 터무니없으면 스트림이 어긋난 것이라 오류다.
    pub fn push(&mut self, bytes: &[u8]) -> AppResult<Vec<Packet>> {
        self.buf.extend_from_slice(bytes);
        let mut out = Vec::new();
        let mut at = 0;
        loop {
            let rest = &self.buf[at..];
            match self.stage {
                // 첫 소켓은 준비 바이트 하나 + 기기 이름 64바이트로 시작한다.
                Stage::Header => {
                    if rest.len() < HEADER {
                        break;
                    }
                    at += HEADER;
                    self.stage = Stage::Meta;
                }
                Stage::Meta => {
                    if rest.len() < META {
                        break;
                    }
                    let codec: String = rest[..4]
                        .iter()
                        .filter(|b| **b != 0)
                        .map(|b| *b as char)
                        .collect();
                    let width = u32::from_be_bytes(rest[4..8].try_into().expect("4 bytes"));
                    let height = u32::from_be_bytes(rest[8..12].try_into().expect("4 bytes"));
                    out.push(Packet::Meta {
                        codec,
                        width,
                        height,
                    });
                    at += META;
                    self.stage = Stage::Frames;
                }
                Stage::Frames => {
                    if rest.len() < FRAME_HEADER {
                        break;
                    }
                    let meta = u64::from_be_bytes(rest[..8].try_into().expect("8 bytes"));
                    let size =
                        u32::from_be_bytes(rest[8..12].try_into().expect("4 bytes")) as usize;
                    if size > MAX_FRAME {
                        return Err(AppError::new(
                            IO,
                            format!("scrcpy 프레임 크기 {size}가 한도를 넘는다(스트림이 어긋남)"),
                        ));
                    }
                    if rest.len() < FRAME_HEADER + size {
                        break;
                    }
                    out.push(Packet::Frame {
                        config: meta & CONFIG_FLAG != 0,
                        key: meta & KEY_FLAG != 0,
                        data: rest[FRAME_HEADER..FRAME_HEADER + size].to_vec(),
                    });
                    at += FRAME_HEADER + size;
                }
            }
        }
        self.buf.drain(..at);
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(meta: u64, data: &[u8]) -> Vec<u8> {
        let mut v = meta.to_be_bytes().to_vec();
        v.extend((data.len() as u32).to_be_bytes());
        v.extend(data);
        v
    }

    fn stream() -> Vec<u8> {
        let mut v = vec![0u8; HEADER];
        v.extend(b"h264");
        v.extend(1080u32.to_be_bytes());
        v.extend(2400u32.to_be_bytes());
        v.extend(frame(CONFIG_FLAG, &[1, 2, 3]));
        v.extend(frame(KEY_FLAG | 7, &[9; 5]));
        v.extend(frame(8, &[4]));
        v
    }

    // 잡는 결함: 소켓이 한 프레임을 여러 조각으로(헤더 중간에서도) 나눠 보낼 때 패킷이 어긋나거나 사라진다.
    #[test]
    fn parser_survives_any_chunking() {
        let all = stream();
        let mut whole = StreamParser::default();
        let expected = whole.push(&all).unwrap();
        assert_eq!(expected.len(), 4);
        assert_eq!(
            expected[0],
            Packet::Meta {
                codec: "h264".into(),
                width: 1080,
                height: 2400
            }
        );
        assert_eq!(
            expected[1],
            Packet::Frame {
                config: true,
                key: false,
                data: vec![1, 2, 3]
            }
        );
        assert_eq!(
            expected[2],
            Packet::Frame {
                config: false,
                key: true,
                data: vec![9; 5]
            }
        );
        assert_eq!(
            expected[3],
            Packet::Frame {
                config: false,
                key: false,
                data: vec![4]
            }
        );
        for chunk in [1usize, 3, 7, 13] {
            let mut p = StreamParser::default();
            let mut got = Vec::new();
            for piece in all.chunks(chunk) {
                got.extend(p.push(piece).unwrap());
            }
            assert_eq!(got, expected, "chunk {chunk}");
        }
    }

    // 잡는 결함: 어긋난 스트림의 거대한 크기를 믿고 메모리를 끝없이 쌓는다.
    #[test]
    fn parser_rejects_absurd_frame_size() {
        let mut v = vec![0u8; HEADER];
        v.extend(b"h264");
        v.extend([0u8; 8]);
        v.extend(frame(0, &[]));
        let n = v.len();
        v[n - 4..].copy_from_slice(&u32::MAX.to_be_bytes());
        assert!(StreamParser::default().push(&v).is_err());
    }

    // 잡는 결함: 해시가 다른 파일(변조·오류 페이지)을 서버로 받아들이고 기기에 올린다.
    #[test]
    fn jar_with_wrong_hash_is_rejected_and_removed() {
        let dir = tempfile::tempdir().unwrap();
        let err = ensure_jar_with(dir.path(), &sha256_hex(b"good"), |dest| {
            Ok(std::fs::write(dest, b"evil")?)
        })
        .unwrap_err();
        assert_eq!(err.kind, IO);
        assert!(!jar_path(dir.path()).exists());
        assert!(!jar_path(dir.path()).with_extension("jar.download").exists());
    }

    // 잡는 결함: 올바른 파일을 받아 두고도 매번 다시 내려받거나, 변조된 옛 파일을 믿고 쓴다.
    #[test]
    fn jar_with_right_hash_is_kept_and_a_tampered_cache_is_refetched() {
        let dir = tempfile::tempdir().unwrap();
        let good = sha256_hex(b"good");
        let path =
            ensure_jar_with(dir.path(), &good, |dest| Ok(std::fs::write(dest, b"good")?)).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"good");
        // 캐시가 맞으면 내려받지 않는다.
        ensure_jar_with(dir.path(), &good, |_| panic!("받으면 안 된다")).unwrap();
        // 캐시가 변조되면 다시 받는다.
        std::fs::write(&path, b"tampered").unwrap();
        ensure_jar_with(dir.path(), &good, |dest| Ok(std::fs::write(dest, b"good")?)).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"good");
    }
}
