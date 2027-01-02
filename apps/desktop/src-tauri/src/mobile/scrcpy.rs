//! scrcpy 서버(v2.4, Genymobile, Apache-2.0) 쓰기: 내려받기, 기기에 올릴 명령, 영상 스트림 파서. Orca의
//! `scrcpy-server-download.ts`·`scrcpy-server-deploy.ts`·`scrcpy-video-frame-parser.ts`와 같은 방식이다.
//!
//! 서버 파일(`scrcpy-server-v2.4`)은 번들하지 않고 처음 쓸 때 GitHub 릴리스에서 받아 앱 데이터 폴더에 버전을 못 박아 둔다.
//! 받은 파일의 SHA-256은 릴리스가 함께 올린 `SHA256SUMS.txt`(v2.4)의 값과 대조한다. 맞지 않으면 쓰지 않고 지운다.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use ergane_platform::process::{Launch, Prepare};
use sha2::{Digest, Sha256};

use crate::error::{AppError, AppResult, IO};
use crate::platform;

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

/// 한 프로세스 안에서 서버 파일 준비를 한 줄로 세운다. 스트림 여럿이 동시에 처음 써도 한 번만 받고, 서로의 임시 파일을 건드리지 않는다.
static PREPARE: Mutex<()> = Mutex::new(());

/// 심링크를 따라가지 않고 일반 파일 하나를 읽는다. 자리가 심링크면 오류다(링크가 가리키는 아무 파일이나 서버로 믿지 않는다).
fn read_regular(path: &Path) -> std::io::Result<Vec<u8>> {
    use std::io::Read;
    let mut file = platform::fs::open_here(std::fs::OpenOptions::new().read(true), path)?;
    if !file.metadata()?.is_file() {
        return Err(std::io::Error::other("일반 파일이 아니다"));
    }
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    Ok(bytes)
}

/// 같은 폴더에 쓸 유일한 임시 파일 이름(프로세스 번호 + 시각 + 순번).
fn unique_sibling(path: &Path, tag: &str) -> PathBuf {
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    path.with_file_name(format!(
        "scrcpy-server-v{VERSION}.{}.{nanos}.{}.{tag}",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    ))
}

/// 이미 있는 파일을 건드리지 않고(배타 생성) 새 파일을 연다. 권한은 소유자만이다.
fn create_new(path: &Path) -> std::io::Result<std::fs::File> {
    ergane_platform::fs::private(std::fs::OpenOptions::new().write(true).create_new(true))
        .open(path)
}

/// 서버 파일을 준비한다. 이미 받아 둔 것이 해시와 맞으면 그대로 쓰고, 아니면 `fetch`(도착 경로를 받아 거기에 쓴다)로 받아
/// 해시가 맞을 때만 제자리에 둔다. 앱은 `fetch`에 `curl`을 넣고 시험은 가짜를 넣는다.
/// 프로세스 안에서 한 줄로 서고, 임시 파일은 호출마다 유일하게 배타 생성하며, 심링크는 믿지 않는다.
pub fn ensure_jar_with(
    data_dir: &Path,
    expected_sha256: &str,
    fetch: impl FnOnce(&Path) -> AppResult<()>,
) -> AppResult<PathBuf> {
    let _one_at_a_time = PREPARE.lock().unwrap_or_else(|e| e.into_inner());
    let path = jar_path(data_dir);
    if read_regular(&path).is_ok_and(|b| sha256_hex(&b) == expected_sha256) {
        return Ok(path);
    }
    // 해시가 안 맞거나 일반 파일이 아닌(심링크 등) 옛 자리는 믿지 않고 치운다(심링크는 링크만 지운다).
    let _ = std::fs::remove_file(&path);
    std::fs::create_dir_all(path.parent().expect("jar path has a parent"))?;
    let partial = unique_sibling(&path, "download");
    drop(create_new(&partial)?);
    let result = fetch(&partial).and_then(|()| {
        let bytes = read_regular(&partial)?;
        if sha256_hex(&bytes) != expected_sha256 {
            return Err(
                AppError::new(IO, "내려받은 scrcpy 서버 파일의 해시가 공식 값과 다르다")
                    .with_text("mobile.bad-download", []),
            );
        }
        ergane_platform::fs::replace(&partial, &path)?;
        Ok(())
    });
    let _ = std::fs::remove_file(&partial);
    result.map(|()| path)
}

/// 기기에 올릴 서버 파일의 사본. 올리기 직전에 파일을 다시 읽어 해시가 맞을 때만 만들고, 올리는 것은 이 사본이다(검증한 바이트 그대로).
/// 그래서 준비 뒤에 원본이 바뀌거나 심링크로 바뀌어도 검증하지 않은 바이트가 올라가지 않는다. 버리면 사본을 지운다.
pub struct PushCopy {
    path: PathBuf,
}

impl PushCopy {
    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for PushCopy {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

pub fn push_copy(jar: &Path, expected_sha256: &str) -> AppResult<PushCopy> {
    use std::io::Write;
    let bytes = read_regular(jar)?;
    if sha256_hex(&bytes) != expected_sha256 {
        return Err(AppError::new(
            IO,
            "scrcpy 서버 파일의 해시가 공식 값과 다르다(올리지 않는다)",
        )
        .with_text("mobile.bad-download", []));
    }
    let path = unique_sibling(jar, "push");
    let mut file = create_new(&path)?;
    let copy = PushCopy { path };
    file.write_all(&bytes)?;
    Ok(copy)
}

/// 자식 프로세스를 돌려 끝나길 기다린다. `cancel`이 서면 자식을 죽이고 취소 오류를 낸다(0.1초마다 본다). 실패하면 stderr를 사유로 쓴다.
fn run_cancellable(
    mut command: std::process::Command,
    cancel: &AtomicBool,
    failed: &str,
) -> AppResult<()> {
    use std::io::Read;
    let mut child = command
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .spawn()?;
    loop {
        if cancel.load(Ordering::SeqCst) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(AppError::new(super::stream::CANCELLED, "중지됨"));
        }
        if let Some(status) = child.try_wait()? {
            if status.success() {
                return Ok(());
            }
            let mut text = String::new();
            if let Some(mut stderr) = child.stderr.take() {
                let _ = stderr.read_to_string(&mut text);
            }
            let text = text.trim();
            return Err(AppError::new(
                IO,
                if text.is_empty() { failed } else { text },
            ));
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// 시스템 `curl`로 받는다(https만, 리다이렉트 따라감, 60초 시한). `cancel`이 서면 curl을 죽이고 그만둔다.
pub fn curl_fetch(dest: &Path, cancel: &AtomicBool) -> AppResult<()> {
    let mut command = std::process::Command::new(platform::mobile::curl());
    command
        .prepare(Launch::Child)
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
        .arg(DOWNLOAD_URL);
    run_cancellable(command, cancel, "scrcpy 서버를 내려받지 못했다")
}

/// 이 값이 버려지면(호출한 쪽이 취소되면) 받기 도중의 curl이 죽는다.
struct CancelOnDrop(Arc<AtomicBool>);

impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

pub async fn ensure_jar(data_dir: PathBuf) -> AppResult<PathBuf> {
    let cancel = Arc::new(AtomicBool::new(false));
    let _on_drop = CancelOnDrop(cancel.clone());
    tokio::task::spawn_blocking(move || {
        ensure_jar_with(&data_dir, SERVER_SHA256, |dest| curl_fetch(dest, &cancel))
    })
    .await
    .map_err(|e| AppError::external(IO, e.to_string()))?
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
    #[cfg(unix)]
    use std::os::unix::fs::symlink;
    #[cfg(windows)]
    use std::os::windows::fs::symlink_file as symlink;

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
        let leftovers = std::fs::read_dir(jar_path(dir.path()).parent().unwrap())
            .unwrap()
            .filter(|e| {
                e.as_ref()
                    .unwrap()
                    .file_name()
                    .to_string_lossy()
                    .ends_with(".download")
            })
            .count();
        assert_eq!(leftovers, 0);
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

    // 잡는 결함: 스트림 여럿이 동시에 처음 쓰면 같은 임시 파일을 서로 지우고 써서 받기가 깨지거나 같은 파일을 여러 번 받는다.
    #[test]
    fn concurrent_first_use_downloads_once_and_every_caller_gets_a_valid_jar() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let dir = tempfile::tempdir().unwrap();
        let good = sha256_hex(b"good");
        let fetches = AtomicUsize::new(0);
        std::thread::scope(|scope| {
            for _ in 0..8 {
                scope.spawn(|| {
                    let path = ensure_jar_with(dir.path(), &good, |dest| {
                        fetches.fetch_add(1, Ordering::SeqCst);
                        std::thread::sleep(std::time::Duration::from_millis(30));
                        Ok(std::fs::write(dest, b"good")?)
                    })
                    .unwrap();
                    assert_eq!(std::fs::read(path).unwrap(), b"good");
                });
            }
        });
        assert_eq!(fetches.load(Ordering::SeqCst), 1);
    }

    // 잡는 결함: 서버 파일 자리를 심링크로 바꿔 두면 링크가 가리키는 아무 파일이나 맞는 해시로 읽혀 기기에 올라간다.
    #[test]
    fn a_symlinked_jar_is_not_trusted_even_if_the_target_has_the_right_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let good = sha256_hex(b"good");
        let elsewhere = dir.path().join("elsewhere.jar");
        std::fs::write(&elsewhere, b"good").unwrap();
        let path = jar_path(dir.path());
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        symlink(&elsewhere, &path).unwrap();
        let fetched = std::cell::Cell::new(false);
        let got = ensure_jar_with(dir.path(), &good, |dest| {
            fetched.set(true);
            Ok(std::fs::write(dest, b"good")?)
        })
        .unwrap();
        assert!(fetched.get(), "심링크를 믿고 다시 받지 않았다");
        assert!(
            !std::fs::symlink_metadata(got)
                .unwrap()
                .file_type()
                .is_symlink()
        );
    }

    // 잡는 결함: 받은 뒤 원본이 바뀌거나 심링크로 바뀌어도 검증하지 않은 바이트를 기기에 올린다. 사본은 올린 뒤 지운다.
    #[test]
    fn push_copy_carries_only_verified_bytes_and_cleans_up() {
        let dir = tempfile::tempdir().unwrap();
        let good = sha256_hex(b"good");
        let jar = dir.path().join("server.jar");
        std::fs::write(&jar, b"good").unwrap();
        let copy_path = {
            let copy = push_copy(&jar, &good).unwrap();
            assert_ne!(copy.path(), jar);
            assert_eq!(std::fs::read(copy.path()).unwrap(), b"good");
            copy.path().to_path_buf()
        };
        assert!(!copy_path.exists());
        std::fs::write(&jar, b"evil").unwrap();
        assert!(push_copy(&jar, &good).is_err());
        let link = dir.path().join("link.jar");
        std::fs::write(dir.path().join("target.jar"), b"good").unwrap();
        symlink(dir.path().join("target.jar"), &link).unwrap();
        assert!(push_copy(&link, &good).is_err());
    }

    // 잡는 결함: 서버 파일을 받는 중에 탭을 닫아도 curl이 끝까지 돌아 시간·대역폭을 쓰고 임시 파일이 남는다.
    #[test]
    fn cancelling_a_download_kills_the_child_promptly_and_leaves_no_temp_file() {
        let dir = tempfile::tempdir().unwrap();
        let cancel = Arc::new(AtomicBool::new(false));
        let flag = cancel.clone();
        let stopper = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(300));
            flag.store(true, Ordering::SeqCst);
        });
        let started = std::time::Instant::now();
        let err = ensure_jar_with(dir.path(), &sha256_hex(b"jar"), |_dest| {
            let mut command = if cfg!(windows) {
                let mut ping = std::process::Command::new("ping");
                ping.args(["-n", "30", "127.0.0.1"]);
                ping
            } else {
                let mut sleep = std::process::Command::new("/bin/sleep");
                sleep.arg("30");
                sleep
            };
            command.stdout(std::process::Stdio::null());
            run_cancellable(command, &cancel, "failed")
        })
        .unwrap_err();
        stopper.join().unwrap();
        assert_eq!(err.kind, super::super::stream::CANCELLED);
        assert!(started.elapsed() < Duration::from_secs(5));
        let leftovers = std::fs::read_dir(jar_path(dir.path()).parent().unwrap())
            .unwrap()
            .count();
        assert_eq!(leftovers, 0);
    }
}
