//! `ergane serve`: 한 기기 하나(spec/03 2.1절).

mod common;

use std::process::Stdio;
use std::time::{Duration, Instant};

// 잡는 결함: 화면 둘이 동시에 core를 띄우면 core가 둘 떠 상태 파일·PTY의 주인이 둘이 된다. 소켓을 남도 쓸 수 있다.
#[test]
fn second_serve_exits_and_socket_is_private() {
    let home = common::temp_home();
    let exe = common::install_into(home.path());
    let spawn = || {
        common::command_at(&exe, home.path())
            .arg("serve")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap()
    };
    let mut a = spawn();
    let mut b = spawn();
    // 소켓의 권한을 바꾼 뒤에 쓰인다.
    let info = home.path().join("ergane/core.json");

    let deadline = Instant::now() + Duration::from_secs(5);
    let (mut exited, mut running) = (vec![], vec![]);
    loop {
        exited.clear();
        running.clear();
        for c in [&mut a, &mut b] {
            match c.try_wait().unwrap() {
                Some(status) => exited.push(status),
                None => running.push(c.id()),
            }
        }
        if exited.len() == 1 && info.exists() {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "5초 안에 하나만 남아야 한다: 끝남 {exited:?}"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(
        exited[0].success(),
        "잠금을 못 잡은 serve는 종료 코드 0이어야 한다"
    );
    assert_eq!(running.len(), 1);
    // 통로가 파일인 macOS만. Windows pipe의 접근 목록은 `platform`의 시험이 본다.
    #[cfg(unix)]
    assert!(ergane_platform::testing::is_private(
        home.path().join("ergane/core.sock")
    ));

    for c in [&mut a, &mut b] {
        let _ = c.kill();
        let _ = c.wait();
    }
}

// 잡는 결함(검토 15): 설치본이 아닌 실행 파일(또는 설치 뒤 바뀐 옛 이미지)이 잠금을 잡고 core로 뜬다.
#[test]
fn serve_outside_installed_path_exits() {
    let home = common::temp_home();
    let started = Instant::now();
    let out = common::command(home.path()).arg("serve").output().unwrap();
    assert_eq!(out.status.code(), Some(0));
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "core로 뜨지 않고 바로 끝나야 한다"
    );
}

// Windows에는 신호가 없다.
// 잡는 결함: SIGTERM·SIGINT(로그아웃, kill)로 죽으면 소켓과 core.json이 남아 다음 화면이 죽은 core에 붙으려 한다.
#[cfg(unix)]
#[test]
fn signal_takes_core_down_cleanly() {
    for sig in [libc::SIGTERM, libc::SIGINT] {
        let home = common::temp_home();
        let exe = common::install_into(home.path());
        let mut c = common::command_at(&exe, home.path())
            .arg("serve")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let sock = home.path().join("ergane/core.sock");
        let info = home.path().join("ergane/core.json");
        let deadline = Instant::now() + Duration::from_secs(5);
        while !(sock.exists() && info.exists()) {
            assert!(Instant::now() < deadline, "core가 5초 안에 떠야 한다");
            std::thread::sleep(Duration::from_millis(20));
        }
        unsafe { libc::kill(c.id() as i32, sig) };
        let deadline = Instant::now() + Duration::from_secs(10);
        let status = loop {
            if let Some(s) = c.try_wait().unwrap() {
                break s;
            }
            if Instant::now() >= deadline {
                let _ = c.kill();
                panic!("신호 {sig}를 받고 10초 안에 내려가야 한다");
            }
            std::thread::sleep(Duration::from_millis(20));
        };
        assert_eq!(status.code(), Some(0), "정상 종료여야 한다(신호 {sig})");
        assert!(!sock.exists(), "소켓이 지워져야 한다(신호 {sig})");
        assert!(!info.exists(), "core.json이 지워져야 한다(신호 {sig})");
    }
}
