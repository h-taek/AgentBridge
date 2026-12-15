//! `agentbridge serve`: 한 기기 하나(spec/03 2.1절).

mod common;

use std::os::unix::fs::PermissionsExt;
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
    let sock = home.path().join("agentbridge/core.sock");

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
        if exited.len() == 1 && sock.exists() {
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
    let mode = std::fs::metadata(&sock).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600);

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
