//! 실제 PTY(`pty_host::PortablePtyHost`)와 가짜 자식(`tests/fake_child/*.sh`)으로 보는 시험.

use std::collections::BTreeMap;
use std::io::BufRead as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use agentbridge_core::contracts::{OutputChunk, PtyHandle, PtyHost, SpawnPlan, SubscriptionEvent};
use agentbridge_core::error::{CoreError, ErrorKind};
use agentbridge_core::pty_host::PortablePtyHost;
use agentbridge_core::types::SessionKind;

fn fake_child(name: &str) -> String {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fake_child")
        .join(name)
        .to_string_lossy()
        .into_owned()
}

struct Spawned {
    _tmp: tempfile::TempDir,
    cwd: PathBuf,
    session: PathBuf,
    signal_log: PathBuf,
    handle: Arc<dyn PtyHandle>,
}

fn spawn(script: &str, cols: u16, rows: u16) -> Spawned {
    try_spawn(script, cols, rows).unwrap_or_else(|e| panic!("띄우지 못했다: {e:?}"))
}

fn try_spawn(script: &str, cols: u16, rows: u16) -> Result<Spawned, CoreError> {
    let tmp = tempfile::tempdir().unwrap();
    let cwd = tmp.path().join("work");
    let session = tmp.path().join("session");
    std::fs::create_dir_all(&cwd).unwrap();
    let signal_log = tmp.path().join("signals.log");
    let env = BTreeMap::from([
        ("HOME".to_owned(), tmp.path().to_string_lossy().into_owned()),
        ("PATH".to_owned(), "/usr/bin:/bin".to_owned()),
        ("AB_PLAN_VAR".to_owned(), "plan".to_owned()),
        (
            "AB_SIGNAL_LOG".to_owned(),
            signal_log.to_string_lossy().into_owned(),
        ),
    ]);
    let handle = PortablePtyHost.spawn(SpawnPlan {
        program: PathBuf::from("/bin/sh"),
        args: vec![fake_child(script)],
        env,
        cwd: cwd.clone(),
        cols,
        rows,
        kind: SessionKind::Shell,
        replay_dir: session.clone(),
    })?;
    Ok(Spawned {
        _tmp: tmp,
        cwd,
        session,
        signal_log,
        handle,
    })
}

/// 화면에 글이 보일 때까지 기다린다.
async fn wait_screen(h: &dyn PtyHandle, needle: &str) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !h.screen_text().contains(needle) {
        assert!(
            Instant::now() < deadline,
            "화면에 {needle:?}가 안 나온다:\n{}",
            h.screen_text()
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

fn terminal(cols: u16, rows: u16) -> vt100::Parser {
    vt100::Parser::new(rows, cols, agentbridge_core::screen::SCROLLBACK_LINES)
}

/// 상태 전체(스크롤백·대체 화면과 그 밑 화면·저장 커서·모드)의 비교값.
fn state(p: &vt100::Parser) -> Vec<u8> {
    p.screen().snapshot_formatted()
}

// 잡는 결함: 늦게 붙은 화면이 '스냅숏 + 그 seq 다음부터의 출력'으로 그린 결과가 처음부터 본 화면과 다르다(seq 빈틈·겹침,
//   스냅숏과 seq가 어긋남, 덩어리가 제어 문자열 가운데서 끊김). 함께: 자식 환경(spec/03 7.1절 값으로 비우고 채움)·작업 폴더·
//   입력·크기 바꾸기가 자식에 닿는지, replay.log가 받은 출력 그대로인지, replay-size.json이 마지막 크기인지.
// 기존 시험이 못 잡는 이유: 단위 시험은 가상 터미널만 보고 실제 PTY 읽기·seq·구독을 거치지 않는다.
// 기대값 출처: 같은 출력을 seq 1부터 받은 가상 터미널(판정 미리 정함: vt100 둘로 비교), spec/03 6.3·7.1절.
// 경우: 스크롤백이 쌓이고 대체 화면이 켜진 채 붙고, 붙은 뒤 크기를 바꾸고 입력하면 대체 화면을 빠져나와 끝난다.
#[tokio::test]
async fn late_viewer_sees_same_screen_as_from_start() {
    let s = spawn("stream.sh", 40, 10);
    let h = s.handle.as_ref();
    let mut from_start = h.subscribe(0).unwrap();
    wait_screen(h, "READY").await;

    let snap = h.snapshot();
    let mut rest = h.subscribe(snap.seq).unwrap();
    h.resize(50, 12).unwrap();
    h.write(b"go\n").unwrap();
    let exit = tokio::time::timeout(Duration::from_secs(10), h.wait())
        .await
        .expect("자식이 끝나지 않는다");
    assert_eq!(exit.code, 0);

    async fn drain(sub: &mut agentbridge_core::contracts::OutputSubscription) -> Vec<OutputChunk> {
        let mut out = Vec::new();
        loop {
            match tokio::time::timeout(Duration::from_secs(10), sub.recv()).await {
                Ok(SubscriptionEvent::Chunk(c)) => out.push(c),
                Ok(SubscriptionEvent::Closed) => return out,
                Ok(SubscriptionEvent::Lagged) => panic!("구독이 밀렸다"),
                Err(_) => panic!("구독이 닫히지 않는다"),
            }
        }
    }
    let all = drain(&mut from_start).await;
    let after = drain(&mut rest).await;
    let seqs: Vec<u64> = all.iter().map(|c| c.seq).collect();
    assert_eq!(
        seqs,
        (1..=all.len() as u64).collect::<Vec<_>>(),
        "seq는 1부터 빈틈없이"
    );
    assert_eq!(
        after.first().map(|c| c.seq),
        Some(snap.seq + 1),
        "스냅숏 다음 seq부터 이어진다"
    );
    assert_eq!(after.as_slice(), &all[usize::try_from(snap.seq).unwrap()..]);

    let mut full = terminal(40, 10);
    let mut joined = terminal(40, 10);
    for c in &all[..usize::try_from(snap.seq).unwrap()] {
        full.process(&c.data);
    }
    joined.process(&snap.data);
    assert_eq!(state(&joined), state(&full), "붙은 직후");
    full.screen_mut().set_size(12, 50);
    joined.screen_mut().set_size(12, 50);
    for c in &after {
        full.process(&c.data);
        joined.process(&c.data);
    }
    assert_eq!(state(&joined), state(&full), "끝까지 이어 그린 뒤");

    // 앞부분은 스크롤백으로 올라가고 대체 화면 글은 사라지므로, 받은 출력 원문에서 본다.
    let text =
        String::from_utf8_lossy(&all.iter().flat_map(|c| c.data.clone()).collect::<Vec<u8>>())
            .into_owned();
    let cwd = std::fs::canonicalize(&s.cwd).unwrap();
    assert!(
        text.contains("env:xterm-256color|en_US.UTF-8|truecolor|plan|unset"),
        "{text}"
    );
    assert!(text.contains(&format!("cwd:{}", cwd.display())), "{text}");
    assert!(text.contains("got:go size:12 50"), "{text}");
    assert!(text.contains("back on main"), "{text}");

    h.close_replay().await.unwrap();
    let log = std::fs::read(s.session.join("replay.log")).unwrap();
    assert_eq!(
        log,
        all.iter().flat_map(|c| c.data.clone()).collect::<Vec<u8>>()
    );
    assert_eq!(
        std::fs::read_to_string(s.session.join("replay-size.json")).unwrap(),
        r#"{"cols":50,"rows":12}"#
    );
}

// 잡는 결함(F2-3): 읽기 스레드가 `replay.log` 쓰기를 마친 뒤에야 seq를 올리고 구독·가상 터미널에 넘겨, 디스크가 느리면 상한 안의
// 출력까지 화면에 안 나온다. 닫을 때 기록이 덜 써진 채 끝나는 것도 함께 본다.
// 기존 시험이 못 잡는 이유: 위 시험은 스냅숏 호출이 답하는 것만 보고 출력이 계속 나오는지는 보지 않는다.
// 기대값 출처: 지시(기록이 막힌 동안에도 상한 안에서 출력이 진행되고, 닫으면 기록이 다 써진다). 기록 내용은 자식이 낸 바이트 수.
// 경우: `replay.log`가 가득 찬 파이프인 채 2MB를 내고 끝 표지를 찍는다 → 화면에 표지가 보인다 → 파이프를 비우며 닫으면 2MB+표지가 다 써진다.
#[tokio::test]
async fn output_flows_while_replay_log_stalls_and_close_writes_it_all() {
    use std::io::Read as _;
    use std::os::unix::ffi::OsStrExt as _;
    use std::os::unix::fs::OpenOptionsExt as _;

    let tmp = tempfile::tempdir().unwrap();
    let cwd = tmp.path().join("work");
    let session = tmp.path().join("session");
    std::fs::create_dir_all(&cwd).unwrap();
    std::fs::create_dir_all(&session).unwrap();
    let fifo = session.join("replay.log");
    let c = std::ffi::CString::new(fifo.as_os_str().as_bytes()).unwrap();
    // SAFETY: c는 끝이 NUL인 경로다.
    assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
    let mut reader = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(&fifo)
        .unwrap();
    let handle = PortablePtyHost
        .spawn(SpawnPlan {
            program: PathBuf::from("/bin/sh"),
            args: vec![
                "-c".into(),
                "head -c 2000000 /dev/zero | tr '\\0' x; printf 'DONE-MARK\\n'; sleep 30".into(),
            ],
            env: BTreeMap::from([("PATH".to_owned(), "/usr/bin:/bin".to_owned())]),
            cwd,
            cols: 40,
            rows: 10,
            kind: SessionKind::Shell,
            replay_dir: session,
        })
        .unwrap();
    let h = handle.as_ref();

    // 파이프를 읽지 않는 동안에도 상한 안의 출력은 화면과 seq에 나온다.
    wait_screen(h, "DONE-MARK").await;
    assert!(h.snapshot().seq > 1);

    // 이제 파이프를 비우며 닫는다. 닫기가 끝났을 때 기록은 다 써져 있고 파이프 쪽은 EOF다.
    let drain = std::thread::spawn(move || {
        let mut total = 0usize;
        let mut buf = vec![0u8; 1 << 16];
        loop {
            match reader.read(&mut buf) {
                Ok(0) => return total,
                Ok(n) => total += n,
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(2));
                }
                Err(e) => panic!("{e}"),
            }
        }
    });
    // FIFO는 fsync가 거절될 수 있어 결과값은 보지 않는다. 확인할 것은 닫기가 끝났을 때 다 써졌는지다.
    let _ = tokio::time::timeout(Duration::from_secs(20), h.close_replay())
        .await
        .expect("닫기가 끝나지 않는다");
    let total = drain.join().unwrap();
    handle.terminate().await;
    assert_eq!(total, 2_000_000 + "DONE-MARK\r\n".len());
}

/// `replay.log` 자리에 FIFO를 만들고, 쓰는 쪽 열기가 막히지 않게 읽는 쪽을 먼저 연다(안 읽으면 파이프가 찬다).
fn stalled_replay_dir(tmp: &Path) -> (PathBuf, std::fs::File) {
    use std::os::unix::ffi::OsStrExt as _;
    use std::os::unix::fs::OpenOptionsExt as _;

    let session = tmp.join("session");
    std::fs::create_dir_all(&session).unwrap();
    let fifo = session.join("replay.log");
    let c = std::ffi::CString::new(fifo.as_os_str().as_bytes()).unwrap();
    // SAFETY: c는 끝이 NUL인 경로다.
    assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
    let reader = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(&fifo)
        .unwrap();
    (session, reader)
}

fn shell_plan(script: &str, tmp: &Path, replay_dir: PathBuf) -> SpawnPlan {
    let cwd = tmp.join("work");
    std::fs::create_dir_all(&cwd).unwrap();
    SpawnPlan {
        program: PathBuf::from("/bin/sh"),
        args: vec!["-c".into(), script.into()],
        env: BTreeMap::from([("PATH".to_owned(), "/usr/bin:/bin".to_owned())]),
        cwd,
        cols: 40,
        rows: 10,
        kind: SessionKind::Shell,
        replay_dir,
    }
}

// 잡는 결함(G3-1): 기록 장치가 멈춘 채면 세션 종료가 `replay.log` 닫기를 끝없이 기다려 SIGTERM이 나가지 않는다(종료가 밀린다).
// 기존 시험이 못 잡는 이유: 위 시험은 닫기 전에 파이프를 비워 주므로 닫기가 끝나는 경우만 본다. 안 비워 주면 어떻게 되는지는 본 적이 없다.
// 기대값 출처: 지시(replay 닫기에 시한 3초, 넘으면 오류로 알리고 다음 단계로) + spec/03 7.4절(SIGTERM, 3초 뒤 SIGKILL). 순서는 닫기 → terminate.
// 경우: `replay.log`가 읽는 쪽이 없는 가득 찬 파이프다 → 닫기는 3초 안팎에 오류로 돌아온다 → 이어 terminate가 SIGTERM으로 끝낸다(SIGKILL 아님).
#[tokio::test]
async fn stalled_replay_close_gives_up_and_term_still_goes_out() {
    let tmp = tempfile::tempdir().unwrap();
    let (session, reader) = stalled_replay_dir(tmp.path());
    let handle = PortablePtyHost
        .spawn(shell_plan(
            "head -c 300000 /dev/zero | tr '\\0' x; printf 'DONE-MARK\\n'; sleep 30",
            tmp.path(),
            session,
        ))
        .unwrap();
    let h = handle.as_ref();
    wait_screen(h, "DONE-MARK").await;

    let started = Instant::now();
    let closed = tokio::time::timeout(Duration::from_secs(10), h.close_replay())
        .await
        .expect("닫기가 시한 없이 기다린다");
    let took = started.elapsed();
    assert!(closed.is_err(), "다 쓰지 못한 닫기는 성공이 아니다");
    assert!(
        took >= Duration::from_secs(2) && took < Duration::from_secs(5),
        "시한(3초)을 지킨다: {took:?}"
    );

    let started = Instant::now();
    let exit = handle.terminate().await;
    assert_eq!(exit.code, 128 + libc::SIGTERM, "SIGTERM으로 끝났다");
    assert!(started.elapsed() < Duration::from_secs(3));
    drop(reader);
}

// 잡는 결함(G3-1): `replay.log` 쓰기가 실패해 기록을 멈췄는데도 닫기가 성공을 돌려줘, 기록이 중간에 끊긴 것을 아무도 모른다.
// 기존 시험이 못 잡는 이유: 쓰기 실패를 흉내 낸 시험이 없었다(기록 스레드 안 시험은 막힘만 본다).
// 기대값 출처: 지시(쓰기 실패는 결과로 알려 로그에 남긴다). 경우: 읽는 쪽이 사라진 파이프(쓰기가 EPIPE) → 자식이 출력을 낸다.
#[tokio::test]
async fn replay_write_failure_is_reported_by_close() {
    let tmp = tempfile::tempdir().unwrap();
    let (session, reader) = stalled_replay_dir(tmp.path());
    let go = tmp.path().join("go");
    let handle = PortablePtyHost
        .spawn(shell_plan(
            &format!(
                "while [ ! -e '{}' ]; do sleep 0.05; done; printf 'DONE-MARK\\n'; sleep 30",
                go.display()
            ),
            tmp.path(),
            session,
        ))
        .unwrap();
    drop(reader); // 열기는 끝났고 읽는 쪽이 없어진다. 이제부터 쓰면 실패한다.
    std::fs::write(&go, b"").unwrap();
    let h = handle.as_ref();
    wait_screen(h, "DONE-MARK").await;

    let closed = tokio::time::timeout(Duration::from_secs(10), h.close_replay())
        .await
        .expect("닫기가 끝나지 않는다");
    handle.terminate().await;
    assert!(closed.is_err(), "쓰기가 실패했는데 닫기가 성공이라고 한다");
}

/// 그 pid가 이미 회수돼 이 프로세스의 자식도 아니고(좀비 아님) 살아 있지도 않은가.
fn reaped_and_gone(pid: libc::pid_t) -> bool {
    let mut status = 0;
    // SAFETY: status는 쓸 수 있는 자리다.
    let waited = unsafe { libc::waitpid(pid, &mut status, libc::WNOHANG) };
    let not_child =
        waited == -1 && std::io::Error::last_os_error().raw_os_error() == Some(libc::ECHILD);
    // SAFETY: 신호 0은 존재만 본다.
    let alive = unsafe { libc::kill(pid, 0) } == 0;
    not_child && !alive
}

// 잡는 결함: SIGTERM을 무시하는 하니스가 탭을 닫아도 끝나지 않고 남거나, 끝난 뒤 회수되지 않아 좀비로 남는다.
// 기존 시험이 못 잡는 이유: 가짜 PtyHost는 신호를 보내지 않는다.
// 기대값 출처: spec/03 7.4절(SIGTERM, 3초 뒤 SIGKILL), 배치 1 `ExitInfo` 약속(신호면 128 + 번호).
// 경우: SIGTERM을 적기만 하는 자식.
#[tokio::test]
async fn term_ignoring_child_is_killed_after_grace_and_reaped() {
    let s = spawn("ignore_term.sh", 40, 10);
    let h = s.handle.as_ref();
    wait_screen(h, "READY").await;
    let pid = libc::pid_t::try_from(h.pid()).unwrap();

    let started = Instant::now();
    let exit = h.terminate().await;
    let took = started.elapsed();

    assert_eq!(exit.code, 128 + libc::SIGKILL, "SIGKILL로 끝났다");
    assert!(
        took >= Duration::from_secs(3) && took < Duration::from_secs(5),
        "SIGTERM 뒤 3초를 기다린 뒤 SIGKILL: {took:?}"
    );
    assert_eq!(
        std::fs::read_to_string(&s.signal_log).unwrap(),
        "TERM\n",
        "SIGTERM을 먼저 받았다"
    );
    assert!(reaped_and_gone(pid), "회수됐고 남아 있지 않다");
}

/// core 대신 PTY를 쥐고 있다가 SIGKILL을 받는 도우미. `core_killed_child_gets_sighup`이 이 시험 파일을 다시 띄워 부른다.
#[test]
#[ignore = "core_killed_child_gets_sighup이 따로 띄워 부르는 도우미"]
fn helper_hold_pty() {
    let Some(log) = std::env::var_os("AB_PTY_HELPER_LOG") else {
        return;
    };
    let tmp = tempfile::tempdir().unwrap();
    let env = BTreeMap::from([
        ("HOME".to_owned(), tmp.path().to_string_lossy().into_owned()),
        ("PATH".to_owned(), "/usr/bin:/bin".to_owned()),
        (
            "AB_SIGNAL_LOG".to_owned(),
            PathBuf::from(log).to_string_lossy().into_owned(),
        ),
    ]);
    let h = PortablePtyHost
        .spawn(SpawnPlan {
            program: PathBuf::from("/bin/sh"),
            args: vec![fake_child("hup.sh")],
            env,
            cwd: tmp.path().to_path_buf(),
            cols: 40,
            rows: 10,
            kind: SessionKind::Shell,
            replay_dir: tmp.path().join("session"),
        })
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while !h.screen_text().contains("READY") {
        assert!(Instant::now() < deadline, "가짜 자식이 뜨지 않는다");
        std::thread::sleep(Duration::from_millis(20));
    }
    println!("pid={}", h.pid());
    std::thread::sleep(Duration::from_secs(60));
}

// 잡는 결함: core가 비정상으로 죽으면(강제 종료) 하니스가 고아로 남아 계속 돈다.
// 기존 시험이 못 잡는 이유: 다른 시험은 core 프로세스가 살아 있는 채로 끝낸다.
// 기대값 출처: plan 4절 3-1 완료 기준(core를 SIGKILL로 죽이면 자식이 SIGHUP으로 끝남).
// 경우: PTY를 쥔 프로세스(이 시험 파일을 다시 띄운 도우미)를 SIGKILL.
#[test]
fn core_killed_child_gets_sighup() {
    let tmp = tempfile::tempdir().unwrap();
    let log = tmp.path().join("signals.log");
    let mut helper = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "helper_hold_pty",
            "--ignored",
            "--nocapture",
            "--test-threads=1",
        ])
        .env("AB_PTY_HELPER_LOG", &log)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let stdout = std::io::BufReader::new(helper.stdout.take().unwrap());
    let pid: libc::pid_t = stdout
        .lines()
        .map_while(Result::ok)
        // libtest가 `test helper_hold_pty ... ` 뒤에 줄바꿈 없이 이어 찍는다.
        .find_map(|l| l.split("pid=").nth(1).map(|p| p.trim().parse().unwrap()))
        .expect("도우미가 자식 pid를 알리지 않았다");

    helper.kill().unwrap(); // SIGKILL
    helper.wait().unwrap();

    let deadline = Instant::now() + Duration::from_secs(5);
    // SAFETY: 신호 0은 존재만 본다.
    while unsafe { libc::kill(pid, 0) } == 0 {
        assert!(
            Instant::now() < deadline,
            "core가 죽은 뒤에도 자식 {pid}가 남아 있다"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(std::fs::read_to_string(&log).unwrap(), "HUP\n");
}

// 잡는 결함: 크기 0(화면이 아직 그려지지 않은 웹뷰가 보낸 값)으로 띄우면 가상 터미널이 패닉해 core가 죽거나, 자식만 떠서 남는다.
// 기존 시험이 못 잡는 이유: 다른 시험은 모두 양의 크기로 띄운다.
// 기대값 출처: 검토 #1(자식을 띄우기 전에 `invalid`로 거절).
// 경우: 폭 0, 높이 0(가상 터미널이 패닉하는 자리가 다르다).
#[test]
fn zero_size_is_rejected_before_spawning() {
    for (cols, rows) in [(0, 10), (40, 0)] {
        match try_spawn("stream.sh", cols, rows) {
            Err(e) => assert_eq!(e.kind, ErrorKind::Invalid, "{cols}x{rows}"),
            Ok(s) => panic!("{cols}x{rows}가 pid {}로 떴다", s.handle.pid()),
        }
    }
}

// 잡는 결함: 디스크가 `replay.log`를 느리게 받는 동안 읽기 스레드가 `out` 잠금을 쥔 채 막혀, 같은 잠금을 쓰는 스냅숏·
// 크기·구독 호출(비동기 실행기 스레드에서 불린다)이 함께 멈춘다. 기존 시험은 쓰기가 늘 즉시 끝나는 일반 파일만 쓴다.
// 기대값 출처: spec/03 7.3절(붙은 화면이 늘 현재 스냅숏을 받는다). 경우: `replay.log`가 가득 찬 파이프(읽는 쪽이 안 읽음)이고
// 출력(12MB)이 기록 대기열 상한을 넘어 읽기 스레드가 기록을 기다리는 중이다. 상한 안의 경우는 아래 시험이 본다.
#[test]
fn snapshot_is_not_blocked_by_a_stalled_replay_log() {
    use std::io::Read as _;
    use std::os::unix::ffi::OsStrExt as _;
    use std::os::unix::fs::OpenOptionsExt as _;

    let tmp = tempfile::tempdir().unwrap();
    let cwd = tmp.path().join("work");
    let session = tmp.path().join("session");
    std::fs::create_dir_all(&cwd).unwrap();
    std::fs::create_dir_all(&session).unwrap();
    let fifo = session.join("replay.log");
    let c = std::ffi::CString::new(fifo.as_os_str().as_bytes()).unwrap();
    // SAFETY: c는 끝이 NUL인 경로다.
    assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
    // 읽는 쪽을 먼저 열어 둬야 쓰는 쪽 열기가 막히지 않는다. 읽지는 않아 파이프가 찬다.
    let mut reader = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(&fifo)
        .unwrap();
    let handle = PortablePtyHost
        .spawn(SpawnPlan {
            program: PathBuf::from("/bin/sh"),
            args: vec![
                "-c".into(),
                "head -c 12000000 /dev/zero | tr '\\0' x; sleep 30".into(),
            ],
            env: BTreeMap::from([("PATH".to_owned(), "/usr/bin:/bin".to_owned())]),
            cwd,
            cols: 40,
            rows: 10,
            kind: SessionKind::Shell,
            replay_dir: session,
        })
        .unwrap();
    std::thread::sleep(Duration::from_millis(500)); // 파이프가 차서 쓰기가 막힐 때까지.

    let (tx, rx) = std::sync::mpsc::channel();
    let h = handle.clone();
    std::thread::spawn(move || tx.send(h.snapshot().seq).ok());
    let answered = rx.recv_timeout(Duration::from_secs(3));

    // 정리: 파이프를 계속 비워 막힌 쓰기를 풀고 자식을 끝낸다.
    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let drain = {
        let stop = stop.clone();
        std::thread::spawn(move || {
            let mut sink = vec![0u8; 1 << 16];
            while !stop.load(std::sync::atomic::Ordering::SeqCst) {
                if !matches!(reader.read(&mut sink), Ok(n) if n > 0) {
                    std::thread::sleep(Duration::from_millis(5));
                }
            }
        })
    };
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(handle.terminate());
    stop.store(true, std::sync::atomic::Ordering::SeqCst);
    drain.join().unwrap();
    assert!(
        answered.is_ok(),
        "replay.log가 막힌 동안에도 스냅숏이 답한다"
    );
}
