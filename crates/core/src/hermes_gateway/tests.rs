use std::os::unix::fs::PermissionsExt;
use std::sync::{Arc, Mutex};

use ergane_platform::env::Program;
use futures_util::{SinkExt, StreamExt};
use tokio::net::{TcpListener, UnixListener};
use tokio_tungstenite::tungstenite::handshake::server::{Request, Response};

use super::*;
use crate::env_probe::ShellEnv;

pub(crate) type Calls = Arc<Mutex<Vec<Value>>>;

/// `homes`를 맡은 가짜 gateway. `answer`는 요청 하나의 답(`result`나 `error`)이고, 답마다 진행 알림을 앞에 보낸다.
pub(crate) async fn serve(
    socket: &Path,
    homes: &[&Path],
    answer: impl Fn(&Value) -> Value + Send + Sync + 'static,
) -> Calls {
    let calls = Calls::default();
    let api = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let served: Vec<Value> = homes
        .iter()
        .map(|h| json!({ "home": h, "profile_id": h }))
        .collect();
    let about = json!({
        "runtime_protocol": 1, "state": "ready", "instance_id": "i", "served_profiles": served,
        "api_origin": format!("http://{}", api.local_addr().unwrap()),
    });
    let control = UnixListener::bind(socket).unwrap();
    tokio::spawn(async move {
        while let Ok((stream, _)) = control.accept().await {
            let mut stream = BufReader::new(stream);
            let mut line = String::new();
            stream.read_line(&mut line).await.unwrap();
            let asked: Value = serde_json::from_str(&line).unwrap();
            let result = match asked["verb"].as_str().unwrap() {
                "identify" => about.clone(),
                _ => json!({ "ticket": "t" }),
            };
            let reply = json!({ "ok": true, "protocol": 1, "id": 1, "result": result });
            let _ = stream.write_all(format!("{reply}\n").as_bytes()).await;
        }
    });
    let seen = calls.clone();
    tokio::spawn(async move {
        while let Ok((stream, _)) = api.accept().await {
            #[allow(clippy::result_large_err)]
            let accept = |request: &Request, mut response: Response| {
                assert_eq!(
                    request.headers()["Sec-WebSocket-Protocol"],
                    "hermes-gateway-v1, hermes-gateway-ticket.t"
                );
                response.headers_mut().insert(
                    "Sec-WebSocket-Protocol",
                    HeaderValue::from_static(WS_PROTOCOL),
                );
                Ok(response)
            };
            let mut ws = tokio_tungstenite::accept_hdr_async(stream, accept)
                .await
                .unwrap();
            while let Some(Ok(Message::Text(text))) = ws.next().await {
                let call: Value = serde_json::from_str(&text).unwrap();
                let event = json!({ "jsonrpc": "2.0", "method": "event", "params": {} });
                let mut reply = answer(&call);
                reply["id"] = call["id"].clone();
                seen.lock().unwrap().push(call);
                for frame in [event, reply] {
                    ws.send(Message::text(frame.to_string())).await.unwrap();
                }
            }
        }
    });
    calls
}

// 잡는 결함: 읽고 바꾸는 사이에 턴이 끝나거나 방금 중단한 턴이 아직 멈추는 중이면 이름 · 폴더 · 삭제가 실패한다. 없는 대화를 다른 오류로 알려 삭제 복구가 판정을
// 미룬다.
#[tokio::test]
async fn a_change_is_retried_against_the_newer_revision() {
    let dir = tempfile::tempdir().unwrap();
    let revision = Mutex::new(6);
    let calls = serve(
        &dir.path().join("gateway.sock"),
        &[dir.path()],
        move |call| {
            let refused =
                |why: &str| json!({ "error": { "message": why, "data": { "reason": why } } });
            if call["params"]["session_id"] != "mine" {
                return refused("not_found");
            }
            if call["method"] == "session.resume" {
                let mut now = revision.lock().unwrap();
                *now += 1;
                return json!({ "result": { "revision": *now, "execution_generation": 3 } });
            }
            match call["params"]["expected_revision"].as_u64() {
                Some(8) => refused("session_busy"),
                Some(9) => json!({ "result": {} }),
                _ => refused("revision_conflict"),
            }
        },
    )
    .await;
    let mut gateway = connected(dir.path()).await.unwrap();
    gateway.rename("mine", "새 이름").await.unwrap();
    let last = calls.lock().unwrap().last().unwrap()["params"].clone();
    assert_eq!(last["expected_revision"], 9);
    assert_eq!(last["payload"], json!({ "title": "새 이름" }));

    let gone = gateway.delete("gone").await.unwrap_err();
    assert_eq!(gone.kind, ErrorKind::NotFound);
}

// 잡는 결함: 홈 경로가 길거나 이름 붙인 프로필을 쓰면 떠 있는 gateway를 찾지 못한다. 이 프로필을 맡지 않은 gateway에 붙어
// 다른 프로필에 대화를 만든다.
#[tokio::test]
async fn the_gateway_that_serves_this_home_is_found() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("root");
    let (work, other) = (root.join("profiles/work"), root.join("profiles/other"));
    std::fs::create_dir_all(&work).unwrap();
    std::fs::create_dir_all(&other).unwrap();
    let socket = dir.path().join("control.sock");
    std::fs::write(
        root.join("gateway.sock.path"),
        format!("{}\n", socket.display()),
    )
    .unwrap();
    serve(&socket, &[&root, &work], |_| json!({ "result": {} })).await;
    assert!(connected(&root).await.is_some());
    assert!(connected(&work).await.is_some());
    assert!(connected(&other).await.is_none());
}

fn fake_hermes(dir: &Path, body: &str) -> Program {
    let exe = dir.join("hermes");
    std::fs::write(&exe, format!("#!/bin/sh\n{body}\n")).unwrap();
    std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
    exe.into()
}

// 잡는 결함: 앞 gateway가 꺼지는 중에 탭을 열면 바로 실패한다. 켜지 못했을 때 Hermes가 말한 이유가 보이지 않는다.
#[tokio::test]
async fn a_refused_start_is_tried_again_and_then_explained() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    std::fs::create_dir(&home).unwrap();
    let exe = fake_hermes(
        dir.path(),
        "echo x >> ../starts; echo '모델이 없다' >&2; exit 1",
    );
    let log = dir.path().join("log/gateway.log");
    let env = ShellEnv::default();
    let err = ensure(&home, &exe, &env, &log).await.err().unwrap();
    assert!(err.message.contains("모델이 없다"), "{}", err.message);

    let starts = dir.path().join("starts");
    std::fs::remove_file(&starts).unwrap();
    let ready_on_second_start = async {
        while std::fs::read_to_string(&starts).unwrap_or_default().len() < 4 {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let answer = |_: &Value| json!({ "result": {} });
        serve(&home.join("gateway.sock"), &[&home], answer).await;
        std::future::pending::<()>().await;
    };
    tokio::select! {
        opened = ensure(&home, &exe, &env, &log) => assert!(opened.is_ok()),
        () = ready_on_second_start => {}
    }
}

// 잡는 결함: 이름 붙인 프로필의 대화를 열 때 기본 프로필의 gateway가 꺼져 있으면 켜지 못한다(Hermes는 그 프로필의
// gateway를 켜 주지 않는다). 기대값 출처: Hermes 0.22.4 실측(research/22).
#[tokio::test]
async fn a_named_profile_is_served_by_the_default_gateway() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("root");
    let work = root.join("profiles/work");
    std::fs::create_dir_all(&work).unwrap();
    // 이름 붙인 프로필에서 켜면 거절하고, 기본 홈에서 켜면 뜬다.
    let exe = fake_hermes(
        dir.path(),
        "case $HERMES_HOME in */profiles/*) exit 1;; esac; : > \"$HERMES_HOME/started\"; exec /bin/sleep 2",
    );
    let log = dir.path().join("log/gateway.log");
    let default_gateway = async {
        while !root.join("started").exists() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let answer = |_: &Value| json!({ "result": {} });
        serve(&root.join("gateway.sock"), &[&root, &work], answer).await;
        std::future::pending::<()>().await;
    };
    let env = ShellEnv::default();
    tokio::select! {
        opened = ensure(&work, &exe, &env, &log) => assert!(opened.is_ok()),
        () = default_gateway => {}
    }
}
