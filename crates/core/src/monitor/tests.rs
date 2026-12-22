//! 모니터 항목 검증 경계값, 보관(`monitors.json`), 명령 출력.

use serde_json::{Value, json};

use super::*;
use crate::cli::tests::{attach_screen, core_with_viewers, run};
use crate::protocol::App;

const NOW: &str = "2026-01-02T03:04:05.000Z";

fn parse(key: &str, v: Value) -> Result<MonitorItem, String> {
    parse_item(key, &v.to_string(), NOW)
}

fn progress() -> Value {
    json!({ "kind": "progress", "title": "다운로드", "value": 3, "max": 10, "label": "GB" })
}

fn line(series: usize, points: usize) -> Value {
    json!({
        "kind": "line",
        "title": "자원",
        "series": (0..series).map(|i| json!({
            "label": format!("s{i}"),
            "points": (0..points).map(|j| json!([j, j * 2])).collect::<Vec<_>>(),
        })).collect::<Vec<_>>(),
        "xLabel": "초",
    })
}

fn labeled(kind: &str, field: &str, n: usize) -> Value {
    json!({
        "kind": kind,
        "title": "t",
        field: (0..n).map(|i| json!({ "label": format!("l{i}"), "value": i })).collect::<Vec<_>>(),
    })
}

fn err(r: Result<MonitorItem, String>) -> String {
    r.expect_err("거절돼야 한다")
}

// 잡는 결함: 키 규칙(소문자·숫자·하이픈 40자)이 한 칸 어긋나 큰 글자·밑줄·41자·빈 키가 들어온다. 키는 `monitors.json`의 기본키라
// 탭의 카드 식별자가 겹치거나 깨진다.
#[test]
fn key_boundaries() {
    for ok in ["a", "0", "-", &"a".repeat(40), "dl-2026-01"] {
        assert!(parse(ok, progress()).is_ok(), "{ok}");
    }
    for bad in ["", "A", "a_b", "a b", "한글", &"a".repeat(41), "a.b"] {
        assert!(err(parse(bad, progress())).contains("모니터 키"), "{bad:?}");
    }
}

// 잡는 결함: 제목 상한이 글자(UTF-16) 단위가 아니라 바이트·코드 포인트로 세어 한글·이모지에서 한도가 달라진다.
#[test]
fn title_limit_counts_utf16_units() {
    let with_title = |t: &str| json!({ "kind": "text", "title": t, "text": "x" });
    assert!(parse("k", with_title(&"가".repeat(80))).is_ok());
    assert!(parse("k", with_title(&"😀".repeat(40))).is_ok());
    assert!(err(parse("k", with_title(&"가".repeat(81)))).contains("title은 80자 이하"));
    assert!(err(parse("k", with_title(&"😀".repeat(41)))).contains("title은 80자 이하"));
    assert!(err(parse("k", with_title("   "))).contains("title이 비어 있다"));
    assert!(err(parse("k", json!({ "kind": "text", "text": "x" }))).contains("title"));
    assert!(
        err(parse(
            "k",
            json!({ "kind": "text", "title": 5, "text": "x" })
        ))
        .contains("title")
    );
}

// 잡는 결함: 종류별 개수 상한이 하나 어긋난다 — 계열 6·점 1,000·조각 12·막대 30·글 2,000자가 경계다.
#[test]
fn per_kind_limits() {
    assert!(parse("k", line(6, 1000)).is_ok());
    assert!(err(parse("k", line(7, 1))).contains("series는 6개 이하"));
    assert!(err(parse("k", line(1, 1001))).contains("series[0].points는 1000개 이하"));
    assert!(parse("k", labeled("donut", "slices", 12)).is_ok());
    assert!(err(parse("k", labeled("donut", "slices", 13))).contains("slices는 12개 이하"));
    assert!(parse("k", labeled("bar", "bars", 30)).is_ok());
    assert!(err(parse("k", labeled("bar", "bars", 31))).contains("bars는 30개 이하"));
    let text = |n: usize| json!({ "kind": "text", "title": "t", "text": "가".repeat(n) });
    assert!(parse("k", text(2000)).is_ok());
    assert!(err(parse("k", text(2001))).contains("text는 2000자 이하"));
}

// 잡는 결함: 무한·NaN·글자 수가 숫자 칸으로 들어와 차트가 NaN으로 그려진다. JSON은 NaN·Infinity를 담지 못하므로 `1e999`와
// 글자 `"NaN"`·`"Infinity"`가 그 입구다.
#[test]
fn non_finite_and_non_numbers_are_rejected() {
    let raw = |body: &str| parse_item("k", body, NOW);
    let e = raw(r#"{"kind":"progress","title":"t","value":1e999,"max":1}"#).unwrap_err();
    assert!(e.contains("유한"), "{e}");
    let e = raw(r#"{"kind":"progress","title":"t","value":1,"max":-1e999}"#).unwrap_err();
    assert!(e.contains("유한"), "{e}");
    for bad in [
        json!("NaN"),
        json!("Infinity"),
        json!("5"),
        json!(null),
        json!([1]),
    ] {
        let e = err(parse(
            "k",
            json!({ "kind": "progress", "title": "t", "value": bad, "max": 1 }),
        ));
        assert!(e.contains("value는 유한한 수"), "{bad}: {e}");
    }
    assert!(
        err(parse(
            "k",
            json!({ "kind": "progress", "title": "t", "value": 1 })
        ))
        .contains("max는 유한한 수")
    );
    // 점은 [x, y] 쌍의 유한한 수.
    for pts in [
        json!([[1]]),
        json!([[1, 2, 3]]),
        json!([[1, "2"]]),
        json!([1, 2]),
    ] {
        let e = err(parse(
            "k",
            json!({ "kind": "line", "title": "t", "series": [{ "label": "a", "points": pts }] }),
        ));
        assert!(e.contains("series[0].points[0]"), "{e}");
    }
    // 아주 큰 유한 수는 받는다.
    assert!(
        parse(
            "k",
            json!({ "kind": "progress", "title": "t", "value": 1.7e308, "max": 1e308 })
        )
        .is_ok()
    );
}

// 잡는 결함: 종류·칸 모양이 틀렸는데 받아 `monitors.json`에 깨진 항목이 남는다.
#[test]
fn wrong_shapes_are_rejected_with_the_field_named() {
    assert!(
        err(parse("k", json!({ "title": "t" })))
            .contains("kind는 progress, text, donut, line, bar")
    );
    assert!(err(parse("k", json!({ "kind": "pie", "title": "t" }))).contains("kind는"));
    assert!(err(parse_item("k", "[1]", NOW)).contains("JSON 객체"));
    assert!(err(parse_item("k", "{", NOW)).contains("올바른 JSON이 아니다"));
    assert!(err(parse("k", json!({ "kind": "text", "title": "t" }))).contains("text는 문자열"));
    assert!(
        err(parse(
            "k",
            json!({ "kind": "donut", "title": "t", "slices": "x" })
        ))
        .contains("slices는 배열")
    );
    assert!(
        err(parse(
            "k",
            json!({ "kind": "bar", "title": "t", "bars": [{ "label": 1, "value": 1 }] })
        ))
        .contains("bars[0].label")
    );
    assert!(
        err(parse(
            "k",
            json!({ "kind": "bar", "title": "t", "bars": [], "unit": 3 })
        ))
        .contains("unit")
    );
    assert!(
        err(parse(
            "k",
            json!({ "kind": "progress", "title": "t", "value": 1, "max": 2, "label": 3 })
        ))
        .contains("label")
    );
}

struct Fx {
    _tmp: tempfile::TempDir,
    core: Core,
    ws_dir: std::path::PathBuf,
    viewers: std::sync::Arc<crate::contracts::fake::FakeViewerLookup>,
}

impl Fx {
    /// 세션 `main`을 데스크톱 화면 하나가 보고 있다(모니터 명령은 그때만 받는다, spec/02 4.1절).
    fn new() -> Fx {
        let fx = Fx::bare();
        attach_screen(&fx.core, &fx.viewers, Some(App::Desktop), "main");
        fx
    }

    /// 세션에 붙은 화면이 없다.
    fn bare() -> Fx {
        let tmp = tempfile::tempdir().unwrap();
        let (core, viewers) = core_with_viewers(tmp.path());
        let ws_dir = core.paths().workspace_dir("w1");
        std::fs::create_dir_all(&ws_dir).unwrap();
        std::fs::write(
            ws_dir.join("workspace.json"),
            json!({ "workspaceId": "w1" }).to_string(),
        )
        .unwrap();
        Fx {
            _tmp: tmp,
            core,
            ws_dir,
            viewers,
        }
    }

    async fn run(&self, argv: &[&str]) -> crate::protocol::CliRunResult {
        run(&self.core, &self.ws_dir, "w1", Some("main"), argv).await
    }
}

// 잡는 결함: 데스크톱이 붙지 않은 세션의 모니터 명령을 받아 항목을 쓰거나 갱신 명령을 돌리고, 데스크톱과 익스텐션이 함께
// 붙은 세션은 거절하거나 '여기선 안 보인다' 안내를 빠뜨린다(spec/02 4.1절).
#[tokio::test]
async fn desktop_only_gate() {
    let text = r#"{"kind":"text","title":"t","text":"x"}"#;
    let refused = |r: crate::protocol::CliRunResult, want: &str| {
        assert_eq!(
            (r.exit_code, r.stdout.as_str(), r.stderr.as_str()),
            (2, "", want)
        );
    };

    let fx = Fx::bare();
    attach_screen(&fx.core, &fx.viewers, Some(App::Antigravity), "main");
    refused(
        fx.run(&["monitor", "set", "a", "--json", text]).await,
        "agentbridge: 이 세션은 Antigravity의 AgentBridge 익스텐션에서 돌고 있다. 모니터는 AgentBridge 데스크톱 앱에서만 된다.\n",
    );
    let (fx_w, folder) = (Fx::bare(), tempfile::tempdir().unwrap());
    std::fs::write(
        fx_w.ws_dir.join("workspace.json"),
        json!({ "workspaceId": "w1", "workspacePath": folder.path() }).to_string(),
    )
    .unwrap();
    attach_screen(&fx_w.core, &fx_w.viewers, Some(App::Vscode), "main");
    let r = fx_w
        .run(&["monitor", "watch", "c", "--every", "1", "--cmd", COUNTER])
        .await;
    assert_eq!(r.exit_code, 2, "{}", r.stderr);
    assert_eq!(
        count(folder.path()),
        0,
        "거절된 watch는 명령을 돌리지 않는다"
    );

    let fx = Fx::bare();
    refused(
        fx.run(&["monitor", "list"]).await,
        "agentbridge: 이 세션을 보고 있는 화면이 없다. 모니터는 AgentBridge 데스크톱 앱에서만 된다.\n",
    );
    refused(
        run(&fx.core, &fx.ws_dir, "w1", None, &["monitor", "list"]).await,
        "agentbridge: 이 세션의 신원을 알 수 없다\n",
    );
    assert!(!fx.core.paths().monitors_json("w1").exists());

    let fx = Fx::new();
    attach_screen(&fx.core, &fx.viewers, Some(App::Vscode), "main");
    let r = fx.run(&["monitor", "set", "a", "--json", text]).await;
    assert_eq!(
        (r.exit_code, r.stdout.as_str()),
        (
            0,
            "모니터 항목을 넣었다 (a, text).\n이 세션은 VS Code의 AgentBridge 익스텐션에서도 열려 있다. 모니터는 AgentBridge 데스크톱 앱에서만 보인다.\n"
        )
    );
}

// 잡는 결함: 같은 키를 다시 넣으면 항목이 둘이 되거나 맨 뒤로 가 카드 순서가 흔들린다. 뺀 뒤에도 남는다.
#[tokio::test]
async fn set_overwrites_in_place_and_remove_drops() {
    let fx = Fx::new();
    let a = r#"{"kind":"progress","title":"A","value":1,"max":2}"#;
    let b = r#"{"kind":"text","title":"B","text":"b"}"#;
    let a2 = r#"{"kind":"progress","title":"A2","value":2,"max":2}"#;
    for (k, j) in [("a", a), ("b", b), ("a", a2)] {
        let r = fx.run(&["monitor", "set", k, "--json", j]).await;
        assert_eq!(r.exit_code, 0, "{}", r.stderr);
    }
    let items = list_items(&fx.core, "w1").await.unwrap();
    assert_eq!(
        items
            .iter()
            .map(|i| (i.key.as_str(), i.title.as_str()))
            .collect::<Vec<_>>(),
        vec![("a", "A2"), ("b", "B")]
    );
    let r = fx.run(&["monitor", "list"]).await;
    assert_eq!(r.stdout, "- a (progress) — A2\n- b (text) — B\n");
    let r = fx.run(&["monitor", "remove", "a"]).await;
    assert_eq!(r.stdout, "모니터 항목을 뺐다 (a).\n");
    let r = fx.run(&["monitor", "remove", "a"]).await;
    assert_eq!(
        (r.exit_code, r.stdout.as_str()),
        (0, "\"a\" 모니터 항목이 없다.\n")
    );
    assert_eq!(list_items(&fx.core, "w1").await.unwrap().len(), 1);
}

// 잡는 결함: 성공 문구가 spec과 다르거나, 거절이 종료 코드 2·`agentbridge: ` 머리로 나가지 않고 파일을 남긴다.
#[tokio::test]
async fn cli_messages_and_refusals() {
    let fx = Fx::new();
    let r = fx
        .run(&[
            "monitor",
            "set",
            "dl",
            "--json",
            r#"{"kind":"bar","title":"t","bars":[]}"#,
        ])
        .await;
    assert_eq!(
        (r.exit_code, r.stdout.as_str()),
        (0, "모니터 항목을 넣었다 (dl, bar).\n")
    );
    let file = fx.core.paths().monitors_json("w1");
    let before = std::fs::read(&file).unwrap();
    let saved: Value = serde_json::from_slice(&before).unwrap();
    assert_eq!(saved["items"][0]["key"], "dl");
    assert_eq!(saved["items"][0]["kind"], "bar");
    assert!(
        saved["items"][0]["updatedAt"]
            .as_str()
            .unwrap()
            .ends_with('Z')
    );

    let cases: Vec<(Vec<&str>, &str)> = vec![
        (
            vec!["monitor", "set"],
            "agentbridge: monitor set에는 모니터 키가 온다\n",
        ),
        (
            vec!["monitor", "set", "--json", "{}"],
            "agentbridge: monitor set에는 모니터 키가 온다\n",
        ),
        (
            vec!["monitor", "set", "k"],
            "agentbridge: monitor set에는 --json이 온다\n",
        ),
        (
            vec!["monitor", "set", "k", "--json"],
            "agentbridge: --json에 값이 없다\n",
        ),
        (
            vec!["monitor", "remove"],
            "agentbridge: monitor remove에는 모니터 키가 온다\n",
        ),
    ];
    for (argv, want) in cases {
        let r = fx.run(&argv).await;
        assert_eq!((r.exit_code, r.stderr.as_str()), (2, want), "{argv:?}");
    }
    let r = fx
        .run(&[
            "monitor",
            "set",
            "BAD",
            "--json",
            r#"{"kind":"text","title":"t","text":"x"}"#,
        ])
        .await;
    assert_eq!(r.exit_code, 2);
    assert!(r.stderr.starts_with("agentbridge: 모니터 키는"));
    let r = fx
        .run(&[
            "monitor",
            "set",
            "k",
            "--json",
            r#"{"kind":"progress","title":"t","value":1e999,"max":1}"#,
        ])
        .await;
    assert_eq!(r.exit_code, 2);
    // 거절은 파일을 바꾸지 않는다.
    assert_eq!(std::fs::read(&file).unwrap(), before);
    assert_eq!(fx.run(&["monitor", "foo"]).await.exit_code, 2);
    // 잘못된 키로 빼려 하면 '없다'가 아니라 키 오류다. 파일은 그대로다.
    for bad in ["BAD", "a_b", &"k".repeat(41)] {
        let r = fx.run(&["monitor", "remove", bad]).await;
        assert_eq!(r.exit_code, 2, "{bad}");
        assert!(r.stderr.starts_with("agentbridge: 모니터 키는"), "{bad}");
    }
    assert_eq!(std::fs::read(&file).unwrap(), before);
}

// 잡는 결함: 목록이 읽기 전용 core에서 막히거나 쓰는 명령이 읽기로 등록된다.
#[tokio::test]
async fn read_write_flags_and_request_are_registered() {
    let fx = Fx::new();
    let flag = |a: &[&str]| {
        let argv: Vec<String> = a.iter().map(|s| (*s).to_owned()).collect();
        crate::cli_dispatch::find(&fx.core, &argv).map(|m| m.mutating)
    };
    assert_eq!(flag(&["monitor", "list"]), Some(false));
    assert_eq!(flag(&["monitor", "set", "k"]), Some(true));
    assert_eq!(flag(&["monitor", "remove", "k"]), Some(true));
    assert!(fx.core.0.handlers.requests.contains_key("monitor.list"));
    // `monitor.list`·`search.query`는 읽기 요청이다.
    assert!(!fx.core.0.handlers.requests["monitor.list"].mutating);
}

// 잡는 결함: 깨진 `monitors.json` 하나가 목록을 영영 막는다. 모양이 틀린 항목은 건너뛰고 다음 쓰기가 파일을 바로잡는다.
#[tokio::test]
async fn broken_file_reads_empty_and_next_write_repairs() {
    let fx = Fx::new();
    let file = fx.core.paths().monitors_json("w1");
    std::fs::write(&file, "{not json").unwrap();
    assert!(list_items(&fx.core, "w1").await.unwrap().is_empty());
    std::fs::write(
        &file,
        json!({ "items": [ { "key": "x" }, { "key": "ok", "kind": "text", "title": "t", "text": "x", "updatedAt": NOW } ] }).to_string(),
    )
    .unwrap();
    let items = list_items(&fx.core, "w1").await.unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].key, "ok");
    let r = fx
        .run(&[
            "monitor",
            "set",
            "n",
            "--json",
            r#"{"kind":"text","title":"t","text":"x"}"#,
        ])
        .await;
    assert_eq!(r.exit_code, 0);
    let keys: Vec<_> = list_items(&fx.core, "w1")
        .await
        .unwrap()
        .into_iter()
        .map(|i| i.key)
        .collect();
    assert_eq!(keys, ["ok", "n"]);
}

// 잡는 결함: 등록되지 않은 워크스페이스(폴더 없음)에 `set`이 폴더와 파일을 만들어 놓는다.
#[tokio::test]
async fn set_for_unregistered_workspace_is_refused_without_files() {
    let fx = Fx::new();
    let ghost = fx.core.paths().workspace_dir("ghost");
    let r = run(
        &fx.core,
        &ghost,
        "ghost",
        Some("main"),
        &[
            "monitor",
            "set",
            "k",
            "--json",
            r#"{"kind":"text","title":"t","text":"x"}"#,
        ],
    )
    .await;
    assert_eq!(
        (r.exit_code, r.stderr.as_str()),
        (2, "agentbridge: 워크스페이스를 찾을 수 없다\n")
    );
    assert!(!ghost.exists());
    assert_eq!(list_items(&fx.core, "ghost").await.unwrap(), vec![]);
    assert!(list_items(&fx.core, "../x").await.is_err());
}

// 잡는 결함: `monitor set`·`remove`가 `monitor.changed`를 그 워크스페이스를 연 화면에 보내지 않거나(탭이 안 그려진다), 다른
// 워크스페이스만 연 화면에도 보낸다. 바뀐 게 없는 `remove`는 보내지 않는다.
#[tokio::test]
async fn monitor_changed_goes_only_to_hosts_with_that_workspace_open() {
    use crate::server::conn::ConnShared;
    use std::sync::Arc;
    let fx = Fx::new();
    let (open, other) = (Arc::new(ConnShared::new(1)), Arc::new(ConnShared::new(2)));
    let h1 = fx.core.attach_host(None, None, open.clone()).unwrap();
    let h2 = fx.core.attach_host(None, None, other.clone()).unwrap();
    fx.core.set_host_workspaces(&h1, vec!["w1".into()]).await;
    fx.core.set_host_workspaces(&h2, vec!["w9".into()]).await;
    let next = |c: Arc<ConnShared>| async move {
        let line = tokio::time::timeout(std::time::Duration::from_millis(300), c.outbox.next())
            .await
            .ok()
            .flatten()?;
        c.outbox.done_writing(line.len());
        serde_json::from_slice::<Value>(&line).ok()
    };
    let text = r#"{"kind":"text","title":"t","text":"x"}"#;
    assert_eq!(
        fx.run(&["monitor", "set", "a", "--json", text])
            .await
            .exit_code,
        0
    );
    let ev = next(open.clone()).await.expect("monitor.changed");
    assert_eq!(ev["method"], "monitor.changed");
    assert_eq!(ev["params"]["workspaceId"], "w1");
    fx.run(&["monitor", "remove", "a"]).await;
    assert_eq!(
        next(open.clone()).await.unwrap()["method"],
        "monitor.changed"
    );
    fx.run(&["monitor", "remove", "a"]).await; // 없는 키: 바뀐 것 없음
    assert!(next(open).await.is_none());
    assert!(next(other).await.is_none());
}

// 잡는 결함: JSON `null`을 값으로 받아 항목에 비정상 칸이 남거나, 필수 칸의 `null`을 통과시킨다.
// 선택 칸의 `null`은 없는 것과 같고, 필수 칸의 `null`은 칸 이름을 적고 거절한다.
#[test]
fn null_is_absent_for_optional_fields_and_rejected_for_required_ones() {
    let item = parse(
        "k",
        json!({"kind":"progress","title":"t","value":1,"max":2,"label":null}),
    )
    .unwrap();
    assert!(
        matches!(item.body, MonitorBody::Progress { label: None, .. }),
        "{item:?}"
    );
    for (v, field) in [
        (
            json!({"kind":"progress","title":null,"value":1,"max":2}),
            "title",
        ),
        (
            json!({"kind":"progress","title":"t","value":null,"max":2}),
            "value",
        ),
        (json!({"kind":"text","title":"t","text":null}), "text"),
        (json!({"kind":"line","title":"t","series":null}), "series"),
        (
            json!({"kind":"line","title":"t","series":[{"label":"a","points":[[1,null]]}]}),
            "points",
        ),
    ] {
        let msg = err(parse("k", v));
        assert!(msg.contains(field), "{field}: {msg}");
    }
}

// 잡는 결함: 색 칸이 아무 문자열이나 받아 카드 style에 그대로 들어가거나, 맞는 16진 색을 거절한다.
#[test]
fn colors_take_only_hex() {
    let with =
        |c: Value| json!({ "kind": "progress", "title": "t", "value": 1, "max": 2, "color": c });
    for ok in ["#abc", "#A1b2C3"] {
        let item = parse("k", with(json!(ok))).unwrap();
        assert!(matches!(item.body, MonitorBody::Progress { color: Some(ref c), .. } if c == ok));
    }
    for bad in [
        json!("red"),
        json!("#abcd"),
        json!("#ggg"),
        json!("abc"),
        json!(3),
    ] {
        assert!(
            err(parse("k", with(bad.clone()))).contains("color"),
            "{bad}"
        );
    }
    let bars = json!({ "kind": "bar", "title": "t", "bars": [{ "label": "a", "value": 1, "color": "url(x)" }] });
    assert!(err(parse("k", bars)).contains("bars[0].color"));
    let series = json!({ "kind": "line", "title": "t", "series": [{ "label": "a", "points": [], "color": "#123456" }] });
    let MonitorBody::Line { series, .. } = parse("k", series).unwrap().body else {
        panic!()
    };
    assert_eq!(series[0].color.as_deref(), Some("#123456"));
}

fn alive(pid: i32) -> bool {
    // SAFETY: 신호 0은 존재만 본다.
    unsafe { libc::kill(pid, 0) == 0 }
}

async fn gone(pid: i32) -> bool {
    for _ in 0..40 {
        if !alive(pid) {
            return true;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    false
}

// 잡는 결함: 갱신 명령이 띄운 자식(ssh 같은)이 명령이 끝나거나 시간을 넘긴 뒤에도 남는다. 실패는 무엇이 틀렸는지 적는다.
#[tokio::test]
async fn run_once_reads_the_item_and_leaves_no_process_behind() {
    use std::time::Duration;
    let dir = tempfile::tempdir().unwrap();
    let cwd = dir.path();
    let item = watch::run_once(
        r#"sleep 30 >/dev/null 2>&1 & echo $! > bg; echo '{"kind":"text","title":"t","text":"ok"}'"#,
        cwd,
        "k",
        Duration::from_secs(5),
    )
    .await
    .unwrap();
    assert!(matches!(item.body, MonitorBody::Text { ref text } if text == "ok"));
    let bg: i32 = std::fs::read_to_string(cwd.join("bg"))
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    assert!(gone(bg).await, "명령이 끝난 뒤 남은 자식");

    let started = std::time::Instant::now();
    let e = watch::run_once(
        "sleep 30 & echo $! > slow; wait",
        cwd,
        "k",
        Duration::from_secs(1),
    )
    .await
    .unwrap_err();
    assert!(e.contains("1초 안에 끝나지 않았다"), "{e}");
    assert!(started.elapsed() < Duration::from_secs(5));
    let slow: i32 = std::fs::read_to_string(cwd.join("slow"))
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    assert!(gone(slow).await, "시간을 넘긴 명령의 자식");

    let e = watch::run_once("echo nope >&2; exit 3", cwd, "k", Duration::from_secs(5))
        .await
        .unwrap_err();
    assert_eq!(e, "명령이 3로 끝났다: nope");
    let e = watch::run_once("echo '{}'", cwd, "k", Duration::from_secs(5))
        .await
        .unwrap_err();
    assert!(e.starts_with("명령 출력이 모니터 항목이 아니다: "), "{e}");
}

/// 워크스페이스 폴더가 있는 고정물(갱신 명령이 그 폴더에서 돈다).
fn fx_with_folder() -> (Fx, tempfile::TempDir) {
    let fx = Fx::new();
    let folder = tempfile::tempdir().unwrap();
    std::fs::write(
        fx.ws_dir.join("workspace.json"),
        json!({ "workspaceId": "w1", "workspacePath": folder.path() }).to_string(),
    )
    .unwrap();
    (fx, folder)
}

/// 한 번 돌 때마다 폴더의 `n`을 하나 올리고 그 수를 글 항목으로 낸다.
const COUNTER: &str = r#"n=$(cat n 2>/dev/null || echo 0); n=$((n+1)); echo $n > n; printf '{"kind":"text","title":"t","text":"%s"}' $n"#;

fn count(folder: &std::path::Path) -> u32 {
    std::fs::read_to_string(folder.join("n"))
        .map(|s| s.trim().parse().unwrap())
        .unwrap_or(0)
}

// 잡는 결함: `monitor watch`가 틀린 명령·주기를 받아 넣거나, 넣을 때 한 번 돌리지 않아 카드가 비거나, 같은 키의
// `monitor set`이 갱신 명령을 남겨 값이 다시 덮인다.
#[tokio::test]
async fn watch_command_runs_once_and_set_drops_it() {
    let (fx, folder) = fx_with_folder();
    let r = fx
        .run(&["monitor", "watch", "c", "--every", "2", "--cmd", COUNTER])
        .await;
    assert_eq!(
        (r.exit_code, r.stdout.as_str()),
        (0, "모니터 항목을 넣었다 (c, text, 2초마다 갱신).\n"),
        "{}",
        r.stderr
    );
    assert_eq!(count(folder.path()), 1);
    let items = list_items(&fx.core, "w1").await.unwrap();
    assert_eq!(
        items[0].watch,
        Some(MonitorWatch {
            cmd: COUNTER.into(),
            every: 2
        })
    );

    for (every, cmd, want) in [
        ("0", "true", "--every에는 1 이상의 정수가 온다"),
        ("3601", "true", "--every는 1~3600초다"),
        ("1", " ", "--cmd가 비어 있다"),
        ("1", "exit 1", "명령이 1로 끝났다"),
    ] {
        let r = fx
            .run(&["monitor", "watch", "x", "--every", every, "--cmd", cmd])
            .await;
        assert_eq!(r.exit_code, 2, "{every} {cmd}");
        assert!(r.stderr.contains(want), "{}", r.stderr);
    }
    assert_eq!(list_items(&fx.core, "w1").await.unwrap().len(), 1);

    let text = r#"{"kind":"text","title":"t","text":"fixed"}"#;
    fx.run(&["monitor", "set", "c", "--json", text]).await;
    assert_eq!(list_items(&fx.core, "w1").await.unwrap()[0].watch, None);
}

// 잡는 결함: 갱신 실패가 마지막 값을 지우거나, 성공해도 실패 문구가 남거나, 빠졌거나 바뀐 항목에 옛 갱신 결과를 써 넣는다.
#[tokio::test]
async fn apply_watch_keeps_value_on_failure_and_skips_replaced_items() {
    let (fx, _folder) = fx_with_folder();
    fx.run(&["monitor", "watch", "c", "--every", "5", "--cmd", COUNTER])
        .await;
    let w = MonitorWatch {
        cmd: COUNTER.into(),
        every: 5,
    };
    assert!(
        apply_watch(&fx.core, "w1", "c", &w, Err("끊김".into()))
            .await
            .unwrap()
    );
    let item = &list_items(&fx.core, "w1").await.unwrap()[0];
    assert_eq!(item.error.as_deref(), Some("끊김"));
    assert!(matches!(item.body, MonitorBody::Text { ref text } if text == "1"));

    let fresh = parse("c", json!({ "kind": "text", "title": "t", "text": "2" })).unwrap();
    assert!(
        apply_watch(&fx.core, "w1", "c", &w, Ok(fresh))
            .await
            .unwrap()
    );
    let item = &list_items(&fx.core, "w1").await.unwrap()[0];
    assert_eq!(
        (item.error.as_deref(), item.watch.as_ref()),
        (None, Some(&w))
    );

    let other = MonitorWatch {
        cmd: "true".into(),
        every: 5,
    };
    let late = parse("c", json!({ "kind": "text", "title": "t", "text": "late" })).unwrap();
    assert!(
        !apply_watch(&fx.core, "w1", "c", &other, Ok(late))
            .await
            .unwrap()
    );
    assert!(
        !apply_watch(&fx.core, "w1", "gone", &w, Err("x".into()))
            .await
            .unwrap()
    );
    let item = &list_items(&fx.core, "w1").await.unwrap()[0];
    assert!(matches!(item.body, MonitorBody::Text { ref text } if text == "2"));
}

async fn monitor_request(
    core: &Core,
    host: Option<&str>,
    method: &str,
) -> Result<Value, CoreError> {
    use crate::protocol::ClientKind;
    use crate::registry::{ConnInfo, Ctx};
    let f = core.0.handlers.requests[method].f.clone();
    let ctx = Ctx::new(
        core.clone(),
        ConnInfo {
            conn_id: 1,
            kind: if host.is_some() {
                ClientKind::Host
            } else {
                ClientKind::Cli
            },
            host_id: host.map(str::to_owned),
            app: None,
            app_version: None,
            session: None,
        },
        None,
    );
    f(ctx, json!({ "workspaceId": "w1" })).await
}

/// `ms` 동안 갱신이 한 번도 돌지 않으면 참.
async fn stays_still(folder: &std::path::Path, ms: u64) -> bool {
    let before = count(folder);
    tokio::time::sleep(std::time::Duration::from_millis(ms)).await;
    count(folder) == before
}

async fn grows(folder: &std::path::Path) -> bool {
    let before = count(folder);
    for _ in 0..60 {
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        if count(folder) > before {
            return true;
        }
    }
    false
}

// 잡는 결함: 모니터 탭을 연 화면이 없는데도 갱신 명령이 계속 돌거나(앱을 꺼도 남는 반복), 다시 열면 돌지 않는다. 같은 화면이
// 열기를 두 번 보내면(다시 붙기) 두 번 세어 닫기 한 번으로 멈추지 않는다. 화면 연결이 아닌 쪽(CLI)은 열 수 없다.
#[tokio::test]
async fn watches_run_only_while_a_host_has_the_monitor_open() {
    use crate::server::conn::ConnShared;
    use std::sync::Arc;
    let (fx, folder) = fx_with_folder();
    let dir = folder.path();
    fx.run(&["monitor", "watch", "c", "--every", "1", "--cmd", COUNTER])
        .await;
    assert!(stays_still(dir, 1500).await, "연 화면이 없으면 돌지 않는다");

    let a = fx
        .core
        .attach_host(None, None, Arc::new(ConnShared::new(1)))
        .unwrap();
    let b = fx
        .core
        .attach_host(None, None, Arc::new(ConnShared::new(2)))
        .unwrap();
    assert!(
        monitor_request(&fx.core, None, "monitor.open")
            .await
            .is_err()
    );
    monitor_request(&fx.core, Some(&a), "monitor.open")
        .await
        .unwrap();
    monitor_request(&fx.core, Some(&a), "monitor.open")
        .await
        .unwrap();
    monitor_request(&fx.core, Some(&b), "monitor.open")
        .await
        .unwrap();
    assert!(grows(dir).await, "열면 돈다");
    monitor_request(&fx.core, Some(&b), "monitor.close")
        .await
        .unwrap();
    assert!(grows(dir).await, "다른 화면이 열고 있으면 계속 돈다");
    monitor_request(&fx.core, Some(&a), "monitor.close")
        .await
        .unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    assert!(stays_still(dir, 2000).await, "모두 닫으면 멈춘다");

    monitor_request(&fx.core, Some(&a), "monitor.open")
        .await
        .unwrap();
    assert!(grows(dir).await, "다시 열면 돈다");
    fx.core.detach_host(&a);
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    assert!(stays_still(dir, 2000).await, "화면이 끊기면 멈춘다");
}
