//! 화면 스트림 하나(탭 하나)를 웹뷰로 보내는 일. 보내는 쪽은 바이너리 채널 하나이고, 메시지는 `[태그 1바이트][내용]`이다.
//!
//! | 태그 | 내용 |
//! |---|---|
//! | 1 상태 | JSON `{ state: 'connecting' \| 'downloading' \| 'ended' \| 'error', kind?, message? }` |
//! | 2 JPEG | iOS 화면 한 장(JPEG 바이트) |
//! | 3 메타 | JSON `{ codec: 'h264', width, height }` — Android 영상 시작 |
//! | 4 설정 | H.264 SPS/PPS(Annex-B) |
//! | 5 키 프레임 | H.264 IDR 화면(Annex-B) |
//! | 6 델타 | H.264 P 프레임(Annex-B) |
//!
//! 채널은 순서를 지켜 전달한다. 웹뷰가 '연결됨'을 알리는 시점은 첫 화면(태그 2나 5)이 그려진 때다.

use std::path::Path;
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use serde_json::json;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};
use tokio::net::TcpStream;
use tokio::process::Command;
use tokio::sync::watch;

use super::process::{self, SHORT};
use super::scrcpy::{self, Packet, StreamParser};
use crate::error::{AppError, AppResult, IO, TIMEOUT};

/// 중지(탭이 닫힘·기기 바뀜)로 준비를 그만둔 것. 실패가 아니라서 웹뷰에 오류로 알리지 않는다.
pub const CANCELLED: &str = "cancelled";

pub const TAG_STATUS: u8 = 1;
pub const TAG_JPEG: u8 = 2;
pub const TAG_META: u8 = 3;
pub const TAG_CONFIG: u8 = 4;
pub const TAG_KEY: u8 = 5;
pub const TAG_DELTA: u8 = 6;

/// 웹뷰로 가는 길. 닫혔으면(탭이 사라짐) `false`다.
pub trait Sink: Send + Sync + 'static {
    fn send(&self, bytes: Vec<u8>) -> bool;
}

fn cancelled() -> AppError {
    AppError::new(CANCELLED, "중지됨")
}

/// 중지 신호가 이미 와 있으면 취소 오류를 낸다.
fn check_stop(stop: &watch::Receiver<bool>) -> AppResult<()> {
    if *stop.borrow() {
        Err(cancelled())
    } else {
        Ok(())
    }
}

/// `work`를 하되 중지 신호(또는 신호를 보낼 쪽이 사라짐)가 오면 그만두고 취소 오류를 돌려준다. 그만둔 외부 명령은 `kill_on_drop`으로 죽는다.
async fn cancellable<T>(
    stop: &mut watch::Receiver<bool>,
    work: impl std::future::Future<Output = AppResult<T>>,
) -> AppResult<T> {
    check_stop(stop)?;
    tokio::select! {
        done = work => done,
        _ = stop.wait_for(|stopped| *stopped) => Err(cancelled()),
    }
}

pub fn packet(tag: u8, payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(1 + payload.len());
    out.push(tag);
    out.extend_from_slice(payload);
    out
}

pub fn status(state: &str, error: Option<&AppError>) -> Vec<u8> {
    let mut value = json!({ "state": state });
    if let Some(e) = error {
        value["kind"] = json!(e.kind);
        value["message"] = json!(e.message);
        value["text"] = json!(e.text);
    }
    packet(TAG_STATUS, value.to_string().as_bytes())
}

// ---------------------------------------------------------------------------------------------------------------------
// Android: scrcpy

/// scrcpy 서버가 한 번에 보낼 영상의 긴 변 상한(iOS와 같다).
const MAX_SIZE: u32 = 1280;
const CONNECT_ATTEMPTS: u32 = 100;

fn new_scid() -> String {
    use std::hash::{BuildHasher, Hasher};
    let n = std::collections::hash_map::RandomState::new()
        .build_hasher()
        .finish();
    // scrcpy는 부호 있는 32비트 수를 8자리 16진수로 받는다.
    format!("{:08x}", (n as u32) & 0x7fff_ffff)
}

/// 서버 파일을 기기에 올리고, 포트를 이어, 서버를 띄워 영상을 `sink`로 흘린다. `stop`이 오면 정리하고 끝난다. 스트림이 끝나는 이유(기기
/// 종료·서버 종료)는 `ended`로, 시작하지 못한 이유는 오류로 돌려준다.
pub async fn run_android(
    adb: &Path,
    serial: &str,
    jar: &Path,
    expected_sha256: &str,
    sink: &dyn Sink,
    stop: &mut watch::Receiver<bool>,
) -> AppResult<()> {
    check_stop(stop)?;
    // 올리는 것은 방금 해시를 다시 확인한 사본이다(원본이 그 사이 바뀌어도 검증 안 된 바이트가 올라가지 않는다).
    let copy = scrcpy::push_copy(jar, expected_sha256)?;
    let copy_text = copy.path().to_string_lossy().into_owned();
    let pushed = cancellable(
        stop,
        process::run(
            adb,
            &["-s", serial, "push", &copy_text, scrcpy::DEVICE_JAR],
            process::LONG,
        ),
    )
    .await;
    drop(copy);
    pushed?.ok("adb push")?;
    let scid = new_scid();
    let forward = cancellable(
        stop,
        process::run(
            adb,
            &[
                "-s",
                serial,
                "forward",
                "tcp:0",
                &format!("localabstract:scrcpy_{scid}"),
            ],
            SHORT,
        ),
    )
    .await;
    let forward = match forward.and_then(|out| out.ok("adb forward")) {
        Ok(out) => out,
        Err(e) => {
            // 답을 받기 전에 그만뒀어도 adb는 포트 연결을 만들었을 수 있다. 우리 소켓 이름으로 찾아 지운다.
            remove_forward_named(adb, serial, &scid).await;
            return Err(e);
        }
    };
    let port: u16 = forward
        .stdout
        .trim()
        .parse()
        .map_err(|_| AppError::new(IO, "adb가 로컬 포트를 알려 주지 않았다"))?;
    let result = match check_stop(stop) {
        Ok(()) => serve(adb, serial, port, &scid, sink, stop).await,
        Err(e) => Err(e),
    };
    // 포트 연결은 서버와 함께 정리한다(중지돼도 한다. 실패해도 무시).
    let _ = process::run(
        adb,
        &["-s", serial, "forward", "--remove", &format!("tcp:{port}")],
        SHORT,
    )
    .await;
    result
}

/// `adb forward --list`에서 이 서버의 소켓 이름(`scrcpy_{scid}`)으로 이어진 포트를 찾아 지운다. 실패는 무시한다.
async fn remove_forward_named(adb: &Path, serial: &str, scid: &str) {
    let Ok(list) = process::run(adb, &["-s", serial, "forward", "--list"], SHORT).await else {
        return;
    };
    let target = format!("localabstract:scrcpy_{scid}");
    for line in list.stdout.lines() {
        let mut fields = line.split_whitespace();
        if let (Some(_), Some(local), Some(remote)) = (fields.next(), fields.next(), fields.next())
            && remote == target
            && local.starts_with("tcp:")
        {
            let _ = process::run(adb, &["-s", serial, "forward", "--remove", local], SHORT).await;
        }
    }
}

/// 켜진 에뮬레이터에서 화면 스트림을 시작한다: 부팅 마침 기다리기 → 서버 파일 준비 → 올리기·연결. `jar`는 서버 파일을 준비하는 작업이다.
pub async fn start_android(
    adb: &Path,
    serial: &str,
    expected_sha256: &str,
    jar: impl std::future::Future<Output = AppResult<std::path::PathBuf>>,
    sink: &dyn Sink,
    stop: &mut watch::Receiver<bool>,
) -> AppResult<()> {
    wait_boot_completed(adb, serial, stop).await?;
    sink.send(status("downloading", None));
    let jar = cancellable(stop, jar).await?;
    sink.send(status("connecting", None));
    run_android(adb, serial, &jar, expected_sha256, sink, stop).await
}

/// 에뮬레이터가 부팅을 마칠 때까지 기다린다(adb에는 보이지만 아직 화면 서버를 못 올리는 때가 있다). 60초 시한.
async fn wait_boot_completed(
    adb: &Path,
    serial: &str,
    stop: &mut watch::Receiver<bool>,
) -> AppResult<()> {
    for _ in 0..60 {
        let out = cancellable(
            stop,
            process::run(
                adb,
                &["-s", serial, "shell", "getprop", "sys.boot_completed"],
                SHORT,
            ),
        )
        .await?;
        if out.stdout.trim() == "1" {
            return Ok(());
        }
        cancellable(stop, async {
            tokio::time::sleep(Duration::from_secs(1)).await;
            Ok(())
        })
        .await?;
    }
    Err(AppError::new(TIMEOUT, "기기가 부팅을 마치지 않았다").with_text("mobile.boot-timeout", []))
}

async fn serve(
    adb: &Path,
    serial: &str,
    port: u16,
    scid: &str,
    sink: &dyn Sink,
    stop: &mut watch::Receiver<bool>,
) -> AppResult<()> {
    let env = process::env().await;
    let mut server = Command::new(adb)
        .env_clear()
        .envs(env.iter())
        .args(["-s", serial, "shell"])
        .args(scrcpy::server_args(scid, MAX_SIZE))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()?;
    // 서버 로그는 끝 몇 줄만 쥔다(시작 실패 때 사유로 쓴다).
    let log = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    for pipe in [
        server
            .stdout
            .take()
            .map(|p| Box::pin(p) as std::pin::Pin<Box<dyn tokio::io::AsyncRead + Send>>),
        server.stderr.take().map(|p| Box::pin(p) as _),
    ]
    .into_iter()
    .flatten()
    {
        let log = log.clone();
        tokio::spawn(async move {
            let mut lines = BufReader::new(pipe).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                let mut log = log.lock().unwrap();
                log.push(line);
                if log.len() > 4 {
                    log.remove(0);
                }
            }
        });
    }
    let server_log = || log.lock().unwrap().join("\n");

    // adb는 서버가 준비되기 전에도 TCP를 받는다. 준비 바이트가 오는 연결만 쓴다.
    let mut parser = StreamParser::default();
    let mut buf = vec![0u8; 64 * 1024];
    let mut stream = None;
    for attempt in 0..CONNECT_ATTEMPTS {
        if *stop.borrow() {
            return Ok(());
        }
        if let Ok(Some(status)) = server.try_wait() {
            // 끝난 서버의 마지막 로그 줄이 읽기 작업에 닿을 틈을 준다.
            tokio::time::sleep(Duration::from_millis(150)).await;
            return Err(AppError::new(
                IO,
                format!(
                    "scrcpy 서버가 영상을 시작하기 전에 끝났다 ({status}) {}",
                    server_log()
                ),
            )
            .with_text("mobile.stream-failed", [("detail", server_log())]));
        }
        if attempt > 0 {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        let Ok(mut socket) = TcpStream::connect(("127.0.0.1", port)).await else {
            continue;
        };
        match tokio::time::timeout(Duration::from_secs(2), socket.read(&mut buf)).await {
            Ok(Ok(n)) if n > 0 => {
                if !forward(&mut parser, &buf[..n], sink)? {
                    return Ok(());
                }
                stream = Some(socket);
                break;
            }
            _ => continue,
        }
    }
    let Some(mut socket) = stream else {
        return Err(AppError::new(
            TIMEOUT,
            format!("scrcpy 영상이 시작되지 않았다 {}", server_log()),
        )
        .with_text("mobile.stream-failed", [("detail", server_log())]));
    };

    loop {
        tokio::select! {
            // `wait_for`는 이미 와 있는 멈춤도 바로 알아챈다(`changed`는 이미 읽은 신호를 놓친다).
            _ = stop.wait_for(|stopped| *stopped) => return Ok(()),
            read = socket.read(&mut buf) => match read {
                Ok(0) | Err(_) => return Ok(()),
                Ok(n) => {
                    if !forward(&mut parser, &buf[..n], sink)? {
                        return Ok(());
                    }
                }
            },
            _ = server.wait() => return Ok(()),
        }
    }
}

/// 받은 바이트를 풀어 `sink`로 보낸다. 웹뷰 쪽이 닫혔으면 `false`다.
fn forward(parser: &mut StreamParser, bytes: &[u8], sink: &dyn Sink) -> AppResult<bool> {
    for p in parser.push(bytes)? {
        let message = match p {
            Packet::Meta {
                codec,
                width,
                height,
            } => packet(
                TAG_META,
                json!({ "codec": codec, "width": width, "height": height })
                    .to_string()
                    .as_bytes(),
            ),
            Packet::Frame {
                config: true, data, ..
            } => packet(TAG_CONFIG, &data),
            Packet::Frame {
                key: true, data, ..
            } => packet(TAG_KEY, &data),
            Packet::Frame { data, .. } => packet(TAG_DELTA, &data),
        };
        if !sink.send(message) {
            return Ok(false);
        }
    }
    Ok(true)
}

// ---------------------------------------------------------------------------------------------------------------------
// iOS: serve-sim 화면 받기

/// 웹뷰로 보내는 iOS 화면의 초당 장수 상한. 시뮬레이터는 60Hz로 그리지만 웹뷰가 그릴 수 있는 만큼만 보낸다.
pub const IOS_MAX_FPS: u64 = 30;

#[cfg(target_os = "macos")]
pub async fn run_ios(
    udid: &str,
    sink: Arc<dyn Sink>,
    stop: &mut watch::Receiver<bool>,
) -> AppResult<()> {
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Instant;

    use super::ios_capture::{IosCapture, Options};

    check_stop(stop)?;
    let closed = Arc::new(tokio::sync::Notify::new());
    let udid = udid.to_string();
    let capture = {
        let (sink, closed) = (sink.clone(), closed.clone());
        let last_sent: Mutex<Option<Instant>> = Mutex::new(None);
        let gone = AtomicBool::new(false);
        let min_gap = Duration::from_millis(1000 / IOS_MAX_FPS);
        tokio::task::spawn_blocking(move || {
            IosCapture::start(&udid, Options::default(), move |frame| {
                if gone.load(Ordering::Relaxed) {
                    return;
                }
                {
                    let mut last = last_sent.lock().unwrap();
                    if last.is_some_and(|t| t.elapsed() < min_gap) {
                        return;
                    }
                    *last = Some(Instant::now());
                }
                if !sink.send(packet(TAG_JPEG, &frame.jpeg)) {
                    gone.store(true, Ordering::Relaxed);
                    closed.notify_one();
                }
            })
        })
        .await
        .map_err(|e| AppError::external(IO, e.to_string()))?
        .map_err(|e| AppError::external(IO, e))?
    };
    tokio::select! {
        _ = stop.wait_for(|stopped| *stopped) => {}
        () = closed.notified() => {}
    }
    // 스레드를 끝까지 기다리되 비동기 실행기를 막지 않는다.
    let _ = tokio::task::spawn_blocking(move || drop(capture)).await;
    Ok(())
}

#[cfg(not(target_os = "macos"))]
pub async fn run_ios(
    _udid: &str,
    _sink: Arc<dyn Sink>,
    _stop: &mut watch::Receiver<bool>,
) -> AppResult<()> {
    Err(AppError::new(
        crate::error::UNAVAILABLE,
        "iOS 시뮬레이터는 macOS에서만 쓴다",
    )
    .with_text("mobile.mac-only", []))
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;
    use std::sync::Mutex;

    use tokio::io::AsyncWriteExt;
    use tokio::net::TcpListener;

    use super::scrcpy::sha256_hex;
    use super::*;

    #[derive(Default)]
    struct VecSink(Mutex<Vec<Vec<u8>>>);

    impl Sink for VecSink {
        fn send(&self, bytes: Vec<u8>) -> bool {
            self.0.lock().unwrap().push(bytes);
            true
        }
    }

    fn fake_adb(dir: &Path, port: u16, shell_exits_at_once: bool) -> std::path::PathBuf {
        let path = dir.join("adb");
        let shell = if shell_exits_at_once {
            "echo boom >&2; exit 3"
        } else {
            "sleep 30"
        };
        std::fs::write(
            &path,
            format!(
                "#!/bin/sh\nshift 2\ncase \"$1\" in\n  push) exit 0 ;;\n  forward) if [ \"$2\" = \"--remove\" ]; then exit 0; fi; echo {port}; exit 0 ;;\n  shell) {shell} ;;\nesac\n"
            ),
        )
        .unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    fn scripted_stream() -> Vec<u8> {
        let mut v = vec![1u8];
        v.extend([0u8; 64]);
        v.extend(b"h264");
        v.extend(720u32.to_be_bytes());
        v.extend(1280u32.to_be_bytes());
        for (meta, data) in [
            (1u64 << 63, vec![0, 0, 0, 1, 0x67]),
            (1u64 << 62, vec![0, 0, 0, 1, 0x65]),
            (2u64, vec![0, 0, 0, 1, 0x41]),
        ] {
            v.extend(meta.to_be_bytes());
            v.extend((data.len() as u32).to_be_bytes());
            v.extend(data);
        }
        v
    }

    // 잡는 결함: 가짜 기기에서 서버를 띄운 뒤 영상이 메타 → 설정 → 키 → 델타 순서로 웹뷰에 가지 않거나, 스트림이 끝나도 정리(포트 제거)가 안 된다.
    #[tokio::test]
    async fn android_stream_reaches_the_sink_in_order() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            socket.write_all(&scripted_stream()).await.unwrap();
        });
        let dir = tempfile::tempdir().unwrap();
        let adb = fake_adb(dir.path(), port, false);
        let jar = dir.path().join("server.jar");
        std::fs::write(&jar, b"jar").unwrap();
        let sink = VecSink::default();
        let (_tx, mut stop) = watch::channel(false);
        run_android(
            &adb,
            "emulator-5554",
            &jar,
            &sha256_hex(b"jar"),
            &sink,
            &mut stop,
        )
        .await
        .unwrap();
        let got = sink.0.lock().unwrap();
        let tags: Vec<u8> = got.iter().map(|m| m[0]).collect();
        assert_eq!(tags, [TAG_META, TAG_CONFIG, TAG_KEY, TAG_DELTA]);
        assert_eq!(
            std::str::from_utf8(&got[0][1..]).unwrap(),
            r#"{"codec":"h264","height":1280,"width":720}"#
        );
    }

    // 잡는 결함: 서버가 영상 시작 전에 죽었는데 100번 재시도(10초)를 다 기다리거나, 사유 없이 '끝남'으로 보인다.
    #[tokio::test]
    async fn android_server_dying_before_video_is_an_error_with_its_log() {
        // 아무도 듣지 않는 포트.
        let port = TcpListener::bind("127.0.0.1:0")
            .await
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let dir = tempfile::tempdir().unwrap();
        let adb = fake_adb(dir.path(), port, true);
        let jar = dir.path().join("server.jar");
        std::fs::write(&jar, b"jar").unwrap();
        let sink = VecSink::default();
        let (_tx, mut stop) = watch::channel(false);
        let started = std::time::Instant::now();
        let err = run_android(
            &adb,
            "emulator-5554",
            &jar,
            &sha256_hex(b"jar"),
            &sink,
            &mut stop,
        )
        .await
        .unwrap_err();
        assert!(
            err.message.contains("영상을 시작하기 전에 끝났다"),
            "{}",
            err.message
        );
        assert!(err.message.contains("boom"), "{}", err.message);
        assert!(started.elapsed() < Duration::from_secs(5));
        assert!(sink.0.lock().unwrap().is_empty());
    }

    /// 부팅이 안 끝난(getprop 0) 가짜 adb. 부른 명령을 `log`에 남긴다.
    fn booting_adb(dir: &Path) -> (std::path::PathBuf, std::path::PathBuf) {
        let log = dir.join("calls.log");
        let path = dir.join("adb");
        std::fs::write(
            &path,
            format!("#!/bin/sh\necho \"$@\" >> {}\nshift 2\ncase \"$1\" in\n  shell) echo 0 ;;\n  forward) echo 1 ;;\nesac\n", log.display()),
        )
        .unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        (path, log)
    }

    // 잡는 결함: 부팅을 기다리는 중·서버 파일을 받는 중에 탭을 닫았는데 중지가 '성공'으로 돌아가 서버 올리기·포트 이음이 이어진다.
    #[tokio::test]
    async fn stopping_while_waiting_for_boot_or_download_cancels_before_anything_is_pushed() {
        let dir = tempfile::tempdir().unwrap();
        let (adb, log) = booting_adb(dir.path());
        let jar = dir.path().join("server.jar");
        std::fs::write(&jar, b"jar").unwrap();
        let sha = sha256_hex(b"jar");
        let sink = VecSink::default();

        // 부팅 대기 중 중지.
        let (tx, mut stop) = watch::channel(false);
        let stopper = tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(300)).await;
            tx.send(true).unwrap();
        });
        let err = start_android(
            &adb,
            "emulator-5554",
            &sha,
            async { Ok(jar.clone()) },
            &sink,
            &mut stop,
        )
        .await
        .unwrap_err();
        stopper.await.unwrap();
        assert_eq!(err.kind, CANCELLED);

        // 서버 파일 받는 중 중지(받기는 끝나지 않는다). 부팅은 끝난 기기로 바꾼다.
        std::fs::write(
            &adb,
            format!(
                "#!/bin/sh\necho \"$@\" >> {}\nshift 2\ncase \"$1\" in\n  shell) echo 1 ;;\nesac\n",
                log.display()
            ),
        )
        .unwrap();
        let (tx, mut stop) = watch::channel(false);
        let stopper = tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(300)).await;
            tx.send(true).unwrap();
        });
        let err = start_android(
            &adb,
            "emulator-5554",
            &sha,
            std::future::pending(),
            &sink,
            &mut stop,
        )
        .await
        .unwrap_err();
        stopper.await.unwrap();
        assert_eq!(err.kind, CANCELLED);

        // 부하가 크면 첫 호출이 돌기도 전에 취소될 수 있어 기록이 없을 수도 있다(그것도 '아무것도 안 올렸다'이다).
        let calls = std::fs::read_to_string(&log).unwrap_or_default();
        assert!(
            !calls.contains("push") && !calls.contains("forward"),
            "중지 뒤에도 준비가 이어졌다: {calls}"
        );
    }

    // 잡는 결함: `adb forward tcp:0`이 포트를 만들고도 답이 오기 전에 취소되면 그 포트 연결이 adb에 남는다(우리 소켓 이름으로 찾아 지워야 한다).
    #[tokio::test]
    async fn cancelling_before_the_forward_answer_still_removes_that_forward() {
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("calls.log");
        let created = dir.path().join("created");
        let adb = dir.path().join("adb");
        std::fs::write(
            &adb,
            format!(
                "#!/bin/sh\necho \"$@\" >> {log}\nshift 2\ncase \"$1\" in\n  push) exit 0 ;;\n  forward) case \"$2\" in\n    tcp:0) echo \"$3\" > {created}; sleep 5 ;;\n    --list) echo \"emulator-5554 tcp:4242 $(cat {created})\"; echo \"emulator-5554 tcp:9999 localabstract:other\" ;;\n    --remove) exit 0 ;;\n  esac ;;\nesac\n",
                log = log.display(),
                created = created.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&adb, std::fs::Permissions::from_mode(0o755)).unwrap();
        let jar = dir.path().join("server.jar");
        std::fs::write(&jar, b"jar").unwrap();
        let (tx, mut stop) = watch::channel(false);
        let stopper = tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(600)).await;
            tx.send(true).unwrap();
        });
        let err = run_android(
            &adb,
            "emulator-5554",
            &jar,
            &sha256_hex(b"jar"),
            &VecSink::default(),
            &mut stop,
        )
        .await
        .unwrap_err();
        stopper.await.unwrap();
        assert_eq!(err.kind, CANCELLED);
        let calls = std::fs::read_to_string(&log).unwrap_or_default();
        assert!(
            calls.contains("forward --remove tcp:4242"),
            "우리 포트 연결이 남았다: {calls}"
        );
        assert!(
            !calls.contains("tcp:9999"),
            "남의 포트 연결을 건드렸다: {calls}"
        );
    }
}
