//! 붙는 순서와 끊김. `ssh`는 원격 명령을 이 기기에서 돌리고 포워딩을 심링크로 흉내 내는 스크립트이고, 원격 앱은 진짜 `server::Hub`다.
use super::*;
use crate::remote::server::Hub;
use std::os::unix::fs::PermissionsExt;
use std::sync::mpsc::{Receiver, channel};

/// 폴더 안의 파일로 흉내를 바꾼다: `ask`(첫 접속 때 물을 글), `right`(맞는 답).
const FAKE_SSH: &str = r#"#!/bin/bash
D="$(dirname "$0")"; S=""; OP=""; L=""; M=""
while [ $# -gt 0 ]; do case "$1" in
  -S) S="$2"; shift;; -O) OP="$2"; shift;; -L) L="$2"; shift;; -M) M=1;; -F|-o) shift;; --) shift; break;; esac; shift; done
if [ -n "$M" ]; then
  if [ -f "$D/ask" ]; then
    ok=""
    for i in 1 2 3; do a="$(python3 "$D/askpass.py" "$(cat "$D/ask")")" || exit 255; echo "$a" >> "$D/tried"; [ "$a" = "$(cat "$D/right")" ] && ok=1 && break; done
    [ -n "$ok" ] || { echo "me@h: Permission denied (password)." >&2; exit 255; }
  fi
  echo x >> "$D/masters"; echo $$ > "$D/master.pid"; touch "$S"; exec sleep 60
fi
if [ -n "$OP" ]; then ln -sf "${L#*:}" "${L%%:*}"; exit 0; fi
PATH="$D/bin:$PATH" exec /bin/sh -s
"#;

const ASKPASS: &str = r#"
import json, os, socket, sys
s = socket.socket(socket.AF_UNIX); s.connect(os.environ["ERGANE_ASKPASS_SOCK"])
s.sendall((json.dumps({"prompt": sys.argv[1]}) + "\n").encode())
l = s.makefile().readline()
if not l: sys.exit(1)
print(json.loads(l)["answer"])
"#;

struct Rig {
    dir: tempfile::TempDir,
    hosts: Arc<Hosts>,
    events: Receiver<Value>,
}

impl Rig {
    fn new() -> Rig {
        // Unix 소켓 경로 한도 때문에 짧은 폴더를 쓴다.
        let dir = tempfile::Builder::new()
            .prefix("abt")
            .tempdir_in("/tmp")
            .unwrap();
        let exe = |p: &std::path::Path, text: &str| {
            std::fs::write(p, text).unwrap();
            std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o755)).unwrap();
        };
        std::fs::create_dir(dir.path().join("bin")).unwrap();
        exe(&dir.path().join("ssh"), FAKE_SSH);
        std::fs::write(dir.path().join("askpass.py"), ASKPASS).unwrap();
        // 원격의 `open`: 불린 것만 적는다.
        let log = dir.path().join("opened");
        exe(
            &dir.path().join("bin/open"),
            &format!("#!/bin/sh\necho x >> {}\n", log.display()),
        );
        let hosts = Hosts::new(Settings {
            me: hello("laptop"),
            program: Program {
                exe: dir.path().join("ssh"),
                config: None,
                env: Some(Arc::new(std::env::vars().collect())),
                askpass: "/usr/bin/false".into(),
            },
            root: dir.path().to_string_lossy().into_owned(),
            bundle: "x".into(),
            second: Duration::from_millis(100),
            on_ready: Box::new(|_| {}),
        });
        let (tx, events) = channel();
        hosts.listen(Arc::new(move |v| tx.send(v).is_ok()));
        Rig { dir, hosts, events }
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    fn lines(&self, name: &str) -> Vec<String> {
        let text = std::fs::read_to_string(self.path(name)).unwrap_or_default();
        text.lines().map(str::to_owned).collect()
    }

    async fn remote_app(&self) -> Arc<Hub> {
        self.remote_app_as(hello("main")).await
    }

    async fn remote_app_as(&self, me: Hello) -> Arc<Hub> {
        let hub = Hub::new(me, None, Arc::default());
        hub.open(self.dir.path(), self.dir.path()).await.unwrap();
        hub
    }

    /// 조건에 맞는 이벤트가 올 때까지 기다린다.
    fn next(&self, what: &str, f: impl Fn(&Value) -> bool) -> Value {
        let until = std::time::Instant::now() + Duration::from_secs(15);
        loop {
            let left = until.saturating_duration_since(std::time::Instant::now());
            let v = self
                .events
                .recv_timeout(left)
                .unwrap_or_else(|_| panic!("{what}이(가) 오지 않았다"));
            if f(&v) {
                return v;
            }
        }
    }

    fn state(&self, s: &str) -> Value {
        self.next(s, |v| v["state"] == s)
    }

    fn cut_network(&self) {
        let pid: i32 = self.lines("master.pid")[0].parse().unwrap();
        unsafe { libc::kill(pid, libc::SIGKILL) };
    }
}

fn hello(id: &str) -> Hello {
    Hello {
        version: "1.0.0".into(),
        client_id: id.into(),
    }
}

// 잡는 결함: 네트워크가 끊겼는데 다시 붙지 않는다. 거꾸로 원격 앱을 끈 것을 네트워크 끊김으로 보아 계속 붙거나, 꺼 둔 앱을 멋대로 띄운다.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_network_cut_reconnects_but_a_quit_app_does_not() {
    let rig = Rig::new();
    let hub = rig.remote_app().await;
    rig.hosts.connect("h", true).unwrap();
    rig.state("ready");
    let old = rig.hosts.live("h").unwrap();

    rig.cut_network();
    let v = rig.state("offline");
    assert_eq!(
        (&v["reason"], &v["retrying"]),
        (&json!("network"), &json!(true))
    );
    // 끊긴 연결로 보낸 명령은 실패로 끝나고 다시 보내지 않는다.
    drop(old);
    assert_eq!(rig.hosts.live("h").err().unwrap().kind, "unavailable");
    rig.state("ready");

    hub.close();
    std::fs::remove_file(rig.path("desktop")).ok();
    rig.cut_network();
    let v = rig.next("원격 앱이 꺼짐", |v| v["reason"] == "app-off");
    assert_eq!(v["retrying"], false);
    assert!(
        rig.lines("opened").is_empty(),
        "저절로 붙을 때는 앱을 띄우지 않는다"
    );

    // 사용자가 누르면 띄운다.
    rig.hosts.connect("h", true).unwrap();
    rig.state("connecting");
    while rig.lines("opened").is_empty() {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    rig.remote_app().await;
    rig.state("ready");
}

// 잡는 결함: 틀린 비밀번호를 기억해 계속 보내거나, 맞은 비밀번호를 끊길 때마다 다시 묻거나, 저절로 붙는 중에 창을 띄운다.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_secret_is_asked_again_only_when_it_was_wrong() {
    let rig = Rig::new();
    let _hub = rig.remote_app().await;
    std::fs::write(rig.path("ask"), "me@h's password: ").unwrap();
    std::fs::write(rig.path("right"), "good").unwrap();
    rig.hosts.connect("h", true).unwrap();
    for (n, answer) in ["bad", "good"].iter().enumerate() {
        let q = rig.next("물음", |v| v["type"] == "question");
        assert_eq!(
            (&q["kind"], &q["again"]),
            (&json!("secret"), &json!(n == 1))
        );
        rig.hosts
            .answer(q["id"].as_u64().unwrap(), Some((*answer).into()));
    }
    rig.state("ready");

    // 다시 붙을 때는 기억한 답을 쓴다.
    rig.cut_network();
    rig.state("offline");
    let v = rig.next("다시 붙음", |v| {
        v["type"] == "question" || v["state"] == "ready"
    });
    assert_eq!(v["state"], "ready");
    assert_eq!(rig.lines("tried"), ["bad", "good", "good"]);

    // 비밀번호가 바뀌면 창을 띄우지 않고 멈춘다.
    std::fs::write(rig.path("right"), "new").unwrap();
    rig.cut_network();
    let v = rig.next("로그인 필요", |v| {
        v["type"] == "question" || v["reason"] == "login-needed"
    });
    assert_eq!(
        (&v["reason"], &v["retrying"]),
        (&json!("login-needed"), &json!(false))
    );
}

// 잡는 결함: 비밀번호 창이 뜬 채 호스트를 목록에서 빼면 창이 남고, 거기 친 비밀번호를 뺀 호스트의 것으로 기억한다.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn forgetting_a_host_drops_its_open_question() {
    let rig = Rig::new();
    let _hub = rig.remote_app().await;
    std::fs::write(rig.path("ask"), "me@h's password: ").unwrap();
    std::fs::write(rig.path("right"), "good").unwrap();
    rig.hosts.connect("h", true).unwrap();
    let q = rig.next("물음", |v| v["type"] == "question");
    rig.hosts.forget("h");
    let v = rig.next("창 닫힘", |v| v["type"] == "question-closed");
    assert_eq!(v["id"], q["id"]);
}

// 잡는 결함: 한 기기에 두 이름으로 붙어 두 연결이 서로를 밀어내거나, 이 기기 자신에게 붙는다.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_same_machine_is_attached_once() {
    let rig = Rig::new();
    let _hub = rig.remote_app().await;
    rig.hosts.connect("h", true).unwrap();
    rig.state("ready");
    rig.hosts.connect("alias", true).unwrap();
    let v = rig.state("offline");
    assert_eq!(
        (&v["reason"], &v["data"]["as"]),
        (&json!("same-device"), &json!("h"))
    );
}

// 잡는 결함: 원격이 정식판의 미리 빌드일 때 옛 버전인 원격이 아니라 이 기기를 업데이트하라고 한다.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_version_mismatch_names_the_older_side() {
    let rig = Rig::new();
    let _hub = rig
        .remote_app_as(Hello {
            version: "1.0.0-dev.2".into(),
            ..hello("remote")
        })
        .await;
    rig.hosts.connect("h", true).unwrap();
    let v = rig.state("offline");
    assert_eq!(
        (&v["reason"], &v["data"]["hostOlder"]),
        (&json!("version"), &json!(true))
    );
}

// 잡는 결함: 포워딩이 이 기기에서 돌던 개발 서버를 가려, 이 기기 프로젝트의 브라우저 탭이 원격 페이지를 보인다.
#[tokio::test]
async fn a_port_someone_listens_on_is_left_alone() {
    for ip in ["0.0.0.0", "127.0.0.1", "::1"] {
        let server = tokio::net::TcpListener::bind((ip, 0)).await.unwrap();
        let port = server.local_addr().unwrap().port();
        assert_ne!(open_port(port).await.unwrap(), port, "{ip}");
        drop(server);
        assert_eq!(open_port(port).await.unwrap(), port, "{ip}");
    }
}

// 진짜 `ssh`로 물음 · 원격 명령 · 소켓 포워딩이 도는지 본다. `sshd`가 필요해 기본으로는 돌지 않는다:
// ERGANE_TEST_SSH_CONFIG=<설정> ERGANE_TEST_SSH_PASSPHRASE=<키 암호> cargo test --lib real_ssh -- --ignored
// 설정에는 처음 보는 호스트 키이고 암호 걸린 키를 쓰는 `Host real`이 있어야 한다.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "접속할 sshd가 필요하다"]
async fn real_ssh_asks_forwards_and_reconnects() {
    let config = PathBuf::from(std::env::var("ERGANE_TEST_SSH_CONFIG").unwrap());
    let passphrase = std::env::var("ERGANE_TEST_SSH_PASSPHRASE").unwrap();
    let mut rig = Rig::new();
    let _hub = rig.remote_app().await;
    let app = std::env::current_exe().unwrap();
    let app = app
        .ancestors()
        .map(|dir| dir.join("ergane-desktop"))
        .find(|p| p.is_file())
        .expect("먼저 앱을 빌드한다");
    rig.hosts = Hosts::new(Settings {
        me: hello("laptop"),
        program: Program {
            exe: "/usr/bin/ssh".into(),
            config: Some(config),
            env: Some(Arc::new(
                std::env::vars()
                    .filter(|(k, _)| k != "SSH_AUTH_SOCK")
                    .collect(),
            )),
            askpass: app,
        },
        root: rig.dir.path().to_string_lossy().into_owned(),
        bundle: "x".into(),
        second: Duration::from_secs(1),
        on_ready: Box::new(|_| {}),
    });
    let (tx, events) = channel();
    rig.events = events;
    rig.hosts.listen(Arc::new(move |v| tx.send(v).is_ok()));
    rig.hosts.connect("real", true).unwrap();
    let q = rig.next("지문", |v| v["type"] == "question");
    eprintln!("{q}");
    assert_eq!(q["kind"], "host-key");
    rig.hosts
        .answer(q["id"].as_u64().unwrap(), Some("yes".into()));
    let q = rig.next("키 암호", |v| v["type"] == "question");
    eprintln!("{q}");
    assert_eq!(q["kind"], "secret");
    rig.hosts
        .answer(q["id"].as_u64().unwrap(), Some(passphrase));
    rig.state("ready");
    let live = rig.hosts.live("real").unwrap();
    let r = live
        .caller
        .call("fs_list", json!({ "dir": rig.dir.path() }), None)
        .await;
    assert!(r.is_ok(), "{r:?}");
    // sshd가 이 기기에 있어 원격 포트는 이 기기도 쓰는 포트다: 빈 포트로 잇고, 그 포트로 원격 서버가 답한다.
    let server = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = server.local_addr().unwrap().port();
    let local = live.port(port, None).await.unwrap();
    assert_ne!(local, port);
    assert_eq!(live.port(port, None).await.unwrap(), local);
    // 포트를 떠보는 연결도 서버에 닿으므로 오는 연결마다 답한다.
    tokio::spawn(async move {
        while let Ok((mut to, _)) = server.accept().await {
            let _ = tokio::io::AsyncWriteExt::write_all(&mut to, b"hi").await;
        }
    });
    let mut from = tokio::net::TcpStream::connect(("127.0.0.1", local))
        .await
        .unwrap();
    let mut got = [0; 2];
    let read = tokio::io::AsyncReadExt::read_exact(&mut from, &mut got);
    tokio::time::timeout(Duration::from_secs(10), read)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(&got, b"hi");
    live.close_ports().await;
    let shut = tokio::net::TcpStream::connect(("127.0.0.1", local)).await;
    assert!(shut.is_err());
    let pid = live.master.lock().await.pid().unwrap();
    drop(live);
    unsafe { libc::kill(pid as i32, libc::SIGKILL) };
    rig.state("offline");
    rig.state("ready");
    rig.hosts.close();
}

// 잡는 결함: 원격 그림 · 영상이 호스트의 파일이 아니라 이 기기의 파일로 풀리거나, 자리가 어긋나거나, 이름만 PDF인 HTML이 문서로 나간다.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn remote_media_comes_from_the_host_with_the_type_of_its_name() {
    use tauri::http::header;
    let rig = Rig::new();
    let _hub = rig.remote_app().await;
    std::fs::write(rig.path("a.pdf"), "<!doctype html>").unwrap();
    rig.hosts.connect("h", true).unwrap();
    rig.state("ready");
    let source = |host: &str| crate::media::Source {
        host: Some(host.into()),
        path: rig.path("a.pdf").to_string_lossy().into_owned(),
    };
    let r = crate::media::serve(Some(&rig.hosts), &source("h"), Some((2, Some(9))))
        .await
        .unwrap();
    assert_eq!(r.headers()[header::CONTENT_TYPE], "application/pdf");
    assert_eq!(r.headers()[header::CONTENT_RANGE], "bytes 2-8/15");
    assert_eq!(r.body(), b"doctype");
    assert!(
        crate::media::serve(Some(&rig.hosts), &source("other"), None)
            .await
            .is_err()
    );
}
