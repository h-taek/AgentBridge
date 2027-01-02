//! CLI 브라우저 명령을 세션에 붙은 데스크톱 화면 하나에 중계한다.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::cli::screens::desktop_only;
use crate::error::CoreError;
use crate::protocol::{
    App, BrowserCommandParams, BrowserResultParams, CliRunResult, Empty, Event, methods,
};
use crate::registry::{CliCtx, Registry};
use tokio::sync::oneshot;

const COMMANDS: &[(&str, &str)] = &[
    ("tabs", "이 워크스페이스의 탭"),
    ("open [<주소>]", "새 탭 열기"),
    ("close <탭>", "탭 닫기"),
    ("go <탭> <주소 | back | forward> [--force]", "이동"),
    ("shot <탭> [--region x0,y0,x1,y1] [--scale s]", "화면 사진"),
    (
        "read <탭> [--interactive] [--depth N] [--ref ref_N] [--max-chars N]",
        "접근성 트리",
    ),
    ("text <탭> [--max-chars N]", "본문 평문"),
    ("find <탭> <질문>", "요소 찾기"),
    (
        "click <탭> <x,y | ref_N> [--right] [--count 2 | 3] [--mods <키>]",
        "클릭",
    ),
    ("hover <탭> <x,y | ref_N>", "마우스 올리기"),
    ("drag <탭> <x,y> <x,y>", "끌기"),
    ("type <탭> <글>", "글자 입력"),
    ("key <탭> <키 …> [--repeat N]", "키 입력"),
    (
        "scroll <탭> <x,y> <up | down | left | right> [--amount N]",
        "휠 스크롤",
    ),
    ("scroll-to <탭> ref_N", "요소로 스크롤"),
    ("wait <초>", "기다림"),
    ("fill <탭> ref_N <값>", "입력 값 넣기"),
    ("js <탭> <코드>", "페이지 안에서 실행"),
    (
        "console <탭> [--pattern <정규식>] [--errors] [--clear] [--limit N]",
        "콘솔 기록",
    ),
    (
        "network <탭> [--url <조각>] [--clear] [--limit N]",
        "네트워크 기록",
    ),
    ("upload <탭> ref_N <경로> …", "파일 넣기"),
    ("drop <탭> <x,y> <경로> …", "파일 끌어 놓기"),
    ("gif <탭> start | stop | export | clear", "동작 녹화"),
    (
        "viewport <탭> <크기> [--color-scheme light | dark | system]",
        "뷰포트와 화면 모드",
    ),
    ("dialog <탭> accept [<글>] | dismiss", "경고창에 답하기"),
    ("batch --json <동작 목록>", "여러 동작을 차례로"),
];

/// CLI와 core가 공유하는 기다림 한도.
pub fn limit(args: &[String]) -> Duration {
    match args.first().map(String::as_str) {
        Some("batch") => Duration::from_secs(120),
        Some("wait") => args
            .get(1)
            .and_then(|s| s.parse::<f64>().ok())
            .and_then(|s| Duration::try_from_secs_f64(s + 10.0).ok())
            .unwrap_or(Duration::from_secs(30)),
        _ => Duration::from_secs(30),
    }
}

type Table = Arc<Mutex<HashMap<String, (String, oneshot::Sender<BrowserResultParams>)>>>;
struct Pending {
    table: Table,
    id: String,
}
impl Drop for Pending {
    fn drop(&mut self) {
        self.table.lock().expect("browser").remove(&self.id);
    }
}
fn disconnected() -> CliRunResult {
    CliRunResult::err("ergane: 데스크톱 앱 연결이 끊겼다.\n", 2)
}

async fn command(ctx: CliCtx, args: Vec<String>, table: Table) -> CliRunResult {
    let valid = args.first().is_some_and(|a| {
        COMMANDS
            .iter()
            .any(|(s, _)| s.split_whitespace().next() == Some(a.as_str()))
    });
    if !valid {
        let mut out = String::from("사용법: ergane browser <동작>\n\n");
        for (name, desc) in COMMANDS {
            out.push_str(&format!("  {name} — {desc}\n"));
        }
        out.push_str("\nclick · hover · drag · type · key · scroll · scroll-to · fill · js · upload · drop · go · open은 --summary \"<글>\"을 받는다(에이전트 탭 주소 줄 아래 띠에 보인다).\n");
        return CliRunResult::err(out, 2);
    }
    let note = match desktop_only(&ctx.core, &ctx.session, "브라우저 조작은") {
        Ok(n) => n,
        Err(r) => return r,
    };
    let session = ctx
        .session
        .session_id
        .as_deref()
        .expect("desktop_only checks session");
    let host = ctx
        .core
        .viewer_lookup()
        .viewers(session)
        .into_iter()
        .filter_map(|id| ctx.core.host(&id))
        .filter(|h| h.app == Some(App::Desktop))
        .max_by_key(|h| (h.focus_seq, h.attached_seq));
    let Some(host) = host else {
        return disconnected();
    };
    let id = uuid::Uuid::new_v4().to_string();
    let (tx, rx) = oneshot::channel();
    if ctx
        .core
        .if_host_alive(&host.host_id, || {
            table
                .lock()
                .expect("browser")
                .insert(id.clone(), (host.host_id.clone(), tx))
        })
        .is_none()
    {
        return disconnected();
    }
    let _pending = Pending {
        table,
        id: id.clone(),
    };
    let duration = limit(&args);
    if !ctx.core.emit_to(
        &host.host_id,
        Event::BrowserCommand(BrowserCommandParams {
            request_id: id,
            session_id: session.to_owned(),
            workspace_id: ctx.session.workspace_id.clone(),
            argv: args.iter().map(|a| crate::cli::args::value(a)).collect(),
        }),
    ) {
        return disconnected();
    }
    // 내려가는 core는 화면의 `browser.result`를 받지 않으므로 기다려도 답이 오지 않는다.
    let answered = tokio::select! {
        r = tokio::time::timeout(duration, rx) => r,
        () = ctx.core.closing() => return disconnected(),
    };
    match answered {
        Ok(Ok(r)) => CliRunResult {
            stdout: r.stdout + &note,
            stderr: r.stderr,
            exit_code: r.exit_code,
        },
        Ok(Err(_)) => disconnected(),
        Err(_) => CliRunResult::err("ergane: 브라우저 조작의 기다림 한도를 넘었다.\n", 2),
    }
}

pub fn register(r: &mut Registry) {
    let table: Table = Default::default();
    let t = table.clone();
    r.cli("browser", move |ctx, args| command(ctx, args, t.clone()));
    let t = table.clone();
    r.handle::<methods::BrowserResult, _, _>(move |ctx, result| {
        let t = t.clone();
        async move {
            let host = ctx
                .conn
                .host_id
                .ok_or_else(|| CoreError::invalid("화면 연결만 브라우저 결과를 보낸다"))?;
            let mut pending = t.lock().expect("browser");
            if pending
                .get(&result.request_id)
                .is_some_and(|(h, _)| *h == host)
                && let Some((_, tx)) = pending.remove(&result.request_id)
            {
                let _ = tx.send(result);
            }
            Ok(Empty {})
        }
    });
    let t = table.clone();
    r.on_host_detached(move |_core, host| {
        let t = t.clone();
        async move {
            t.lock().expect("browser").retain(|_, (h, _)| *h != host);
        }
    });
    r.on_shutdown(move |_core, _| {
        let t = table.clone();
        async move {
            t.lock().expect("browser").clear();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        cli::tests::{attach_screen, run},
        contracts::fake::FakeViewerLookup,
        core::Core,
        paths::{HomeEnv, Paths},
        protocol::{ClientKind, CloseReason},
        registry::{ConnInfo, Ctx},
        server::conn::ConnShared,
    };
    use serde_json::{Value, json};
    use std::{collections::BTreeMap, sync::Arc};

    fn fixture() -> (tempfile::TempDir, Core, Arc<FakeViewerLookup>) {
        let tmp = tempfile::tempdir().unwrap();
        let env = HomeEnv::isolated(tmp.path());
        let paths = Paths::new(&env, false);
        let viewers = Arc::new(FakeViewerLookup::default());
        let mut registry = Registry::new();
        registry.provide_viewer_lookup(viewers.clone());
        super::register(&mut registry);
        let core = Core::new(
            env,
            paths,
            "0.0.0-test".into(),
            BTreeMap::new(),
            Duration::from_secs(5),
            registry,
        );
        (tmp, core, viewers)
    }
    fn screen(core: &Core, viewers: &FakeViewerLookup) -> (String, Arc<ConnShared>) {
        let conn = Arc::new(ConnShared::new(91));
        let host = core
            .attach_host(Some(App::Desktop), None, conn.clone())
            .unwrap();
        viewers
            .viewers
            .lock()
            .unwrap()
            .entry("s".into())
            .or_default()
            .push(host.clone());
        (host, conn)
    }
    async fn event(conn: &ConnShared) -> Value {
        let line = tokio::time::timeout(Duration::from_secs(2), conn.outbox.next())
            .await
            .unwrap()
            .unwrap();
        conn.outbox.done_writing(line.len());
        serde_json::from_slice(&line).unwrap()
    }
    fn start(
        core: &Core,
        dir: &std::path::Path,
        action: &'static str,
    ) -> tokio::task::JoinHandle<CliRunResult> {
        let core = core.clone();
        let dir = dir.to_owned();
        tokio::spawn(async move { run(&core, &dir, "w", Some("s"), &["browser", action]).await })
    }
    async fn result(core: &Core, host: &str, id: &str, text: &str) {
        let f = core.0.handlers.requests["browser.result"].f.clone();
        let ctx = Ctx::new(
            core.clone(),
            ConnInfo {
                conn_id: 1,
                kind: ClientKind::Host,
                host_id: Some(host.into()),
                app: Some(App::Desktop),
                app_version: None,
                session: None,
            },
            None,
        );
        f(
            ctx,
            json!({"requestId": id, "stdout": text, "stderr": "", "exitCode": 0}),
        )
        .await
        .unwrap();
    }
    // 잡는 결함: 동시에 기다리는 명령의 엇갈린 결과가 다른 요청으로 돌아간다.
    #[tokio::test]
    async fn crossed_results_follow_request_id() {
        let (tmp, core, viewers) = fixture();
        let (host, conn) = screen(&core, &viewers);
        let a = start(&core, tmp.path(), "tabs");
        let ea = event(&conn).await;
        let b = start(&core, tmp.path(), "open");
        let eb = event(&conn).await;
        result(
            &core,
            &host,
            eb["params"]["requestId"].as_str().unwrap(),
            "second",
        )
        .await;
        result(
            &core,
            &host,
            ea["params"]["requestId"].as_str().unwrap(),
            "first",
        )
        .await;
        assert_eq!(a.await.unwrap().stdout, "first");
        assert_eq!(b.await.unwrap().stdout, "second");
        let dialog = start(&core, tmp.path(), "dialog");
        let ev = event(&conn).await;
        assert_eq!(ev["params"]["argv"], json!(["dialog"]));
        result(
            &core,
            &host,
            ev["params"]["requestId"].as_str().unwrap(),
            "done",
        )
        .await;
        assert_eq!(dialog.await.unwrap().stdout, "done");
        let c = core.clone();
        let dir = tmp.path().to_owned();
        let action = tokio::spawn(async move {
            run(
                &c,
                &dir,
                "w",
                Some("s"),
                &["browser", "type", "t1", "글", "--summary", "입력 중"],
            )
            .await
        });
        let ev = event(&conn).await;
        assert_eq!(
            ev["params"]["argv"],
            json!(["type", "t1", "글", "--summary", "입력 중"])
        );
        result(
            &core,
            &host,
            ev["params"]["requestId"].as_str().unwrap(),
            "ok",
        )
        .await;
        assert_eq!(action.await.unwrap().stdout, "ok");
    }
    // 잡는 결함: 화면이 끊어져도 명령이 기다림 한도까지 매달린다.
    #[tokio::test]
    async fn disconnect_unblocks_waiter() {
        let (tmp, core, viewers) = fixture();
        let (host, conn) = screen(&core, &viewers);
        let task = start(&core, tmp.path(), "tabs");
        event(&conn).await;
        core.detach_host(&host);
        let r = tokio::time::timeout(Duration::from_secs(2), task)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            (r.exit_code, r.stderr.as_str()),
            (2, "ergane: 데스크톱 앱 연결이 끊겼다.\n")
        );
    }
    // 잡는 결함: 내려가는 core가 받지 않을 브라우저 결과를 한도까지 기다려 내려가기가 늦어진다(spec/03 2.1절).
    #[tokio::test]
    async fn closing_core_ends_the_wait() {
        let (tmp, core, viewers) = fixture();
        let (_host, conn) = screen(&core, &viewers);
        let task = start(&core, tmp.path(), "tabs");
        event(&conn).await;
        // 다른 수락 작업이 남아 있어 내려갈 때 할 일(표 비우기)은 아직 돌지 않는다.
        let _held = core.reserve_spawn().unwrap();
        let closing = core.clone();
        let down = tokio::spawn(async move { closing.shutdown(CloseReason::Replace).await });
        let r = tokio::time::timeout(Duration::from_secs(2), task)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(r.stderr, "ergane: 데스크톱 앱 연결이 끊겼다.\n");
        down.abort();
    }
    // 잡는 결함: 다른 화면이나 모르는 요청의 결과가 기다리던 명령을 끝낸다.
    #[tokio::test]
    async fn wrong_host_and_unknown_id_are_ignored() {
        let (tmp, core, viewers) = fixture();
        let (host, conn) = screen(&core, &viewers);
        let other = attach_screen(&core, &viewers, Some(App::Desktop), "other");
        let mut task = start(&core, tmp.path(), "tabs");
        let ev = event(&conn).await;
        let id = ev["params"]["requestId"].as_str().unwrap();
        result(&core, &other, id, "wrong").await;
        result(&core, &host, "unknown", "wrong").await;
        assert!(
            tokio::time::timeout(Duration::from_millis(30), &mut task)
                .await
                .is_err()
        );
        result(&core, &host, id, "right").await;
        assert_eq!(task.await.unwrap().stdout, "right");
    }
    // 잡는 결함: 익스텐션 전용 세션의 브라우저 명령을 중계한다.
    #[tokio::test]
    async fn extension_only_is_rejected() {
        let (tmp, core, viewers) = fixture();
        let conn = Arc::new(ConnShared::new(92));
        let host = core
            .attach_host(Some(App::Vscode), None, conn.clone())
            .unwrap();
        viewers
            .viewers
            .lock()
            .unwrap()
            .entry("s".into())
            .or_default()
            .push(host);
        let r = run(&core, tmp.path(), "w", Some("s"), &["browser", "tabs"]).await;
        assert_eq!(r.exit_code, 2);
        assert!(r.stderr.contains("브라우저 조작은"));
        assert!(
            tokio::time::timeout(Duration::from_millis(30), conn.outbox.next())
                .await
                .is_err()
        );
    }
    // 잡는 결함: 브라우저 명령의 한도가 기본 CLI 한도로 잘리거나 wait 시간을 빠뜨린다.
    #[test]
    fn browser_limits_follow_command() {
        let args = |words: &[&str]| words.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(limit(&args(&["batch"])), Duration::from_secs(120));
        assert_eq!(limit(&args(&["wait", "2.5"])), Duration::from_millis(12500));
        assert_eq!(limit(&args(&["wait", "bad"])), Duration::from_secs(30));
        assert_eq!(limit(&args(&["tabs"])), Duration::from_secs(30));
    }
    // 잡는 결함: 마지막 초점을 받은 데스크톱 대신 다른 화면에 명령이 간다.
    #[tokio::test]
    async fn last_focused_desktop_receives_command() {
        let (tmp, core, viewers) = fixture();
        let (first, conn) = screen(&core, &viewers);
        let (_, other) = screen(&core, &viewers);
        core.record_focus(&first);
        let task = start(&core, tmp.path(), "tabs");
        let ev = event(&conn).await;
        assert!(
            tokio::time::timeout(Duration::from_millis(30), other.outbox.next())
                .await
                .is_err()
        );
        result(
            &core,
            &first,
            ev["params"]["requestId"].as_str().unwrap(),
            "ok",
        )
        .await;
        assert_eq!(task.await.unwrap().stdout, "ok");
    }
    // 잡는 결함: 동작이 없거나 틀리면 판정 메시지를 내고 사용법을 숨긴다.
    #[tokio::test]
    async fn missing_or_unknown_action_lists_commands() {
        let (tmp, core, _) = fixture();
        for args in [&["browser"][..], &["browser", "unknown"][..]] {
            let r = run(&core, tmp.path(), "w", None, args).await;
            assert_eq!(r.exit_code, 2);
            assert!(r.stderr.contains("tabs"));
            assert!(r.stderr.contains("batch"));
            assert!(r.stderr.contains("dialog <탭> accept [<글>] | dismiss"));
            assert!(r.stderr.contains("--summary \"<글>\""));
        }
    }
}
