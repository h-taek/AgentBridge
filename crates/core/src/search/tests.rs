//! `search.query`: 세션 제목, 원문 턴·요약·스냅샷 세 종류의 대화 결과.

use serde_json::json;

use super::*;
use crate::cli::tests::core_in;
use crate::paths::{HomeEnv, Paths};

fn turn(id: &str, session: &str, user: &str, answer: &str) -> serde_json::Value {
    json!({
        "id": id, "workspaceId": "w1", "sessionId": session, "model": "claude",
        "startedAt": "2026-01-01T00:00:00.000Z", "completedAt": "2026-01-01T00:01:00.000Z",
        "user": user, "userBytes": 1, "assistantBody": answer, "assistantBodyBytes": 1,
        "toolCalls": [],
    })
}

fn ir(goal: &str) -> serde_json::Value {
    json!({
        "contextId": "c", "meta": { "createdAt": "x", "updatedAt": "2026-01-01T00:30:00.000Z", "lastModel": "claude", "workspacePath": "/r" },
        "intent": { "goal": goal }, "decisions": [], "files": [], "commands": [], "tests": [], "pending": [],
    })
}

fn jsonl(v: &[serde_json::Value]) -> String {
    v.iter().map(|x| format!("{x}\n")).collect()
}

fn workspace(paths: &Paths, id: &str, title: &str, sessions: serde_json::Value) {
    let d = paths.workspace_dir(id);
    std::fs::create_dir_all(d.join("archive")).unwrap();
    std::fs::write(
        paths.workspace_json(id),
        json!({ "workspaceId": id, "title": title, "workspacePath": "/r", "sessions": sessions })
            .to_string(),
    )
    .unwrap();
}

fn session(id: &str, title: Option<&str>) -> serde_json::Value {
    let mut v = json!({ "sessionId": id, "model": "claude", "modelSessionId": null, "createdAt": "x", "closedAt": null });
    if let Some(t) = title {
        v["title"] = json!(t);
    }
    v
}

struct Fx {
    _tmp: tempfile::TempDir,
    paths: Paths,
}

impl Fx {
    fn new() -> Fx {
        let tmp = tempfile::tempdir().unwrap();
        let paths = Paths::new(&HomeEnv::isolated(tmp.path()), false);
        Fx { _tmp: tmp, paths }
    }
}

fn ids(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| (*s).to_owned()).collect()
}

// 잡는 결함: 대화 결과 세 종류(원문 턴·요약·스냅샷)의 식별 칸이 섞인다 — 원문 턴은 세션 id와 턴 id, 요약은 워크스페이스뿐,
// 스냅샷은 워크스페이스 id와 스냅샷 파일 이름이어야 화면이 맞는 곳을 연다.
#[test]
fn three_conversation_sources_carry_their_own_identifiers() {
    let fx = Fx::new();
    workspace(
        &fx.paths,
        "w1",
        "알파 프로젝트",
        json!([session("s1", Some("배포 작업"))]),
    );
    std::fs::write(
        fx.paths.turns_jsonl("w1"),
        jsonl(&[turn("t1", "s1", "바나나 껍질을 어떻게 하지", "그냥 버린다")]),
    )
    .unwrap();
    std::fs::write(fx.paths.ir_json("w1"), ir("바나나 앱 만들기").to_string()).unwrap();
    let snap = "compressed_2026-01-01T00-00-00-000Z.jsonl";
    std::fs::write(
        fx.paths.archive_dir("w1").join(snap),
        format!(
            "{}{}",
            jsonl(&[json!({ "type": "ir_snapshot", "archivedAt": "2026-01-01T00:40:00.000Z", "ir": ir("옛 목표") })]),
            jsonl(&[turn("t0", "s1", "옛 질문", "바나나는 노랗다")])
        ),
    )
    .unwrap();

    let out = search_blocking(&fx.paths, "바나나", &ids(&["w1"]));
    assert!(out.sessions.is_empty());
    let kinds: Vec<_> = out.conversations.iter().map(|c| c.source).collect();
    assert_eq!(
        kinds,
        [
            ConversationSource::Turn,
            ConversationSource::Ir,
            ConversationSource::Snapshot
        ]
    );

    let turn_hit = &out.conversations[0];
    assert_eq!(turn_hit.workspace_id, "w1");
    assert_eq!(turn_hit.session_id.as_deref(), Some("s1"));
    assert_eq!(turn_hit.turn_id.as_deref(), Some("t1"));
    assert_eq!(turn_hit.snapshot_name, None);
    assert_eq!(turn_hit.title, "배포 작업");
    assert_eq!(turn_hit.excerpt, "바나나 껍질을 어떻게 하지");
    // 시각은 원천마다 다르다: 턴 끝난 시각, 요약 마지막 수정, 스냅샷 보관 시각(스냅샷 안 요약의 수정 시각이 아니다).
    assert_eq!(turn_hit.updated_at, "2026-01-01T00:01:00.000Z");

    let ir_hit = &out.conversations[1];
    assert_eq!(
        (
            ir_hit.session_id.as_deref(),
            ir_hit.turn_id.as_deref(),
            ir_hit.snapshot_name.as_deref()
        ),
        (None, None, None)
    );
    assert_eq!(ir_hit.title, "알파 프로젝트");
    assert_eq!(ir_hit.excerpt, "바나나 앱 만들기");
    assert_eq!(ir_hit.updated_at, "2026-01-01T00:30:00.000Z");

    let snap_hit = &out.conversations[2];
    assert_eq!(snap_hit.workspace_id, "w1");
    assert_eq!(snap_hit.snapshot_name.as_deref(), Some(snap));
    assert_eq!(
        (snap_hit.session_id.as_deref(), snap_hit.turn_id.as_deref()),
        (None, None)
    );
    assert_eq!(snap_hit.title, "알파 프로젝트");
    assert_eq!(snap_hit.excerpt, "바나나는 노랗다");
    assert_eq!(snap_hit.updated_at, "2026-01-01T00:40:00.000Z");
}

// 잡는 결함: 세션 찾기가 대화 본문까지 훑거나, 대소문자를 가리거나, 제목 없는 세션을 하니스 이름으로 잘못 맞힌다.
#[test]
fn sessions_match_titles_only_case_insensitively_across_workspaces() {
    let fx = Fx::new();
    workspace(
        &fx.paths,
        "w1",
        "Alpha",
        json!([
            {
                "sessionId": "s1", "model": "claude", "modelSessionId": null, "closedAt": null,
                "title": "Release Notes", "createdAt": "2026-01-01T00:00:00.000Z",
                "lastChattedAt": "2026-01-02T00:00:00.000Z",
            },
            session("s2", None),
        ]),
    );
    workspace(
        &fx.paths,
        "w2",
        "Beta",
        json!([{
            "sessionId": "s3", "model": "claude", "modelSessionId": null, "closedAt": null,
            "title": "release prep", "createdAt": "2026-01-03T00:00:00.000Z",
        }]),
    );
    std::fs::write(
        fx.paths.turns_jsonl("w1"),
        jsonl(&[turn("t1", "s2", "release 얘기", "응")]),
    )
    .unwrap();

    let out = search_blocking(&fx.paths, "  RELEASE ", &ids(&["w1", "w2"]));
    let got: Vec<_> = out
        .sessions
        .iter()
        .map(|s| {
            (
                s.workspace_id.as_str(),
                s.session_id.as_str(),
                s.title.as_str(),
                s.workspace_title.as_str(),
            )
        })
        .collect();
    assert_eq!(
        got,
        [
            ("w1", "s1", "Release Notes", "Alpha"),
            ("w2", "s3", "release prep", "Beta")
        ]
    );
    // 마지막 활동: 마지막 대화가 있으면 그 시각, 없으면 생성 시각.
    let at: Vec<_> = out.sessions.iter().map(|s| s.updated_at.as_str()).collect();
    assert_eq!(at, ["2026-01-02T00:00:00.000Z", "2026-01-03T00:00:00.000Z"]);
    // 본문은 대화 결과로 따로 나온다. 제목 없는 세션 s2의 본문 히트 제목은 하니스 이름이다.
    assert_eq!(out.conversations.len(), 1);
    assert_eq!(out.conversations[0].title, "Claude");
}

// 잡는 결함: 찾는 글이 비었을 때 전부가 걸리거나, 없는·위험한·겹친 워크스페이스 id가 오류·중복·경로 탈출이 된다.
#[test]
fn empty_query_and_odd_workspace_ids() {
    let fx = Fx::new();
    workspace(&fx.paths, "w1", "A", json!([session("s1", Some("abc"))]));
    for q in ["", "   ", "\n\t"] {
        assert_eq!(
            search_blocking(&fx.paths, q, &ids(&["w1"])),
            SearchQueryResult {
                sessions: vec![],
                conversations: vec![]
            }
        );
    }
    let out = search_blocking(&fx.paths, "abc", &ids(&["nope", "../w1", "", "w1", "w1"]));
    assert_eq!(out.sessions.len(), 1);
}

// 잡는 결함: 원문 턴이 오래된 것부터 나와 최근 대화가 목록 끝에 묻힌다. 상한이 없어 한 워크스페이스가 결과를 가득 채운다.
#[test]
fn turns_newest_first_and_capped() {
    let fx = Fx::new();
    workspace(&fx.paths, "w1", "A", json!([session("s1", Some("t"))]));
    let many: Vec<_> = (0..MAX_HITS + 20)
        .map(|i| turn(&format!("t{i}"), "s1", "needle here", "x"))
        .collect();
    std::fs::write(fx.paths.turns_jsonl("w1"), jsonl(&many)).unwrap();
    let out = search_blocking(&fx.paths, "needle", &ids(&["w1"]));
    assert_eq!(out.conversations.len(), MAX_HITS);
    assert_eq!(
        out.conversations[0].turn_id.as_deref(),
        Some(format!("t{}", MAX_HITS + 19).as_str())
    );
}

// 잡는 결함: 대목이 줄바꿈 그대로 나와 한 줄 결과 칸이 깨지거나, 긴 글에서 찾은 자리가 잘려 나간다. 한글·이모지 중간에서
// 잘려 글자가 깨진다.
#[test]
fn excerpt_windows_the_match_on_one_line() {
    assert_eq!(
        excerpt("앞\n줄  바꿈 NEEDLE 뒤", "needle").as_deref(),
        Some("앞 줄 바꿈 NEEDLE 뒤")
    );
    assert_eq!(excerpt("없다", "needle"), None);
    let long = format!("{}needle{}", "가".repeat(100), "😀".repeat(100));
    let ex = excerpt(&long, "needle").unwrap();
    assert!(ex.starts_with('…') && ex.ends_with('…'));
    assert!(ex.contains("needle"));
    assert_eq!(ex.chars().count(), 1 + 40 + 6 + 80 + 1);
    // 앞이 짧으면 앞 말줄임이 없다.
    assert!(
        !excerpt(&format!("ab needle{}", "x".repeat(200)), "needle")
            .unwrap()
            .starts_with('…')
    );
}

// 잡는 결함: 소문자로 바꾸면 길이가 달라지는 글자(`İ` → `i̇`)가 앞에 있으면 찾은 자리를 원문의 글자 위치로 잘못 옮겨, 대목이
// 찾은 글을 빗나간다.
#[test]
fn excerpt_survives_case_mapping_that_changes_length() {
    let text = format!("{}needle 뒤", "İ".repeat(60));
    let ex = excerpt(&text, "needle").unwrap();
    assert!(ex.contains("needle 뒤"), "{ex}");
    assert!(ex.starts_with('…'));
    // 원문 글자는 그대로 보인다(소문자로 바뀐 글이 아니다).
    assert!(ex.contains('İ'));
    // 찾는 글이 늘어난 글자를 포함해도 맞는다.
    assert!(excerpt("xİy", "i̇y").is_some());
}

// 잡는 결함(F2-5): 검색어는 문자열 단위로 소문자로 바꾸고(그리스어 `ΟΣ` → `ος`, 끝 시그마) 본문은 글자 단위로 바꿔(`ΟΣ` → `οσ`)
// 같은 글을 찾아도 맞지 않는다. 기존 시험은 `excerpt`에 이미 소문자인 검색어를 넣어 검색어를 만드는 `search_blocking` 경로를 지나지 않는다.
// 기대값: 사용자가 본문과 같은 글(`ΟΣ`)을 치면 찾고, 끝 시그마로 쓴 소문자 본문(`ος`)도 예전처럼 찾는다. `İ`는 두 글자로 바뀌어도 찾는다.
#[test]
fn query_and_text_are_case_folded_the_same_way() {
    let fx = Fx::new();
    workspace(&fx.paths, "w1", "A", json!([session("s1", Some("t"))]));
    let turns = [
        turn("upper", "s1", "ΣΟΦΟΣ", "x"),
        turn("lower", "s1", "σοφος", "x"),
        turn("istanbul", "s1", "İstanbul 여행", "x"),
        turn("other", "s1", "아무 말", "x"),
    ];
    std::fs::write(fx.paths.turns_jsonl("w1"), jsonl(&turns)).unwrap();
    let found = |q: &str| -> Vec<String> {
        let mut v: Vec<_> = search_blocking(&fx.paths, q, &ids(&["w1"]))
            .conversations
            .into_iter()
            .filter_map(|c| c.turn_id)
            .collect();
        v.sort();
        v
    };
    assert_eq!(found("ΣΟΦΟΣ"), ["lower", "upper"]);
    assert_eq!(found("σοφος"), ["lower", "upper"]);
    assert_eq!(found("İSTANBUL"), ["istanbul"]);
}

/// 등록된 `search.query` 처리기를 요청 그대로 부른다. `host`가 없으면 화면이 아닌 연결(CLI)이다.
async fn request(
    core: &crate::core::Core,
    host: Option<&str>,
    text: &str,
    workspace_ids: &[&str],
) -> Result<serde_json::Value, crate::error::CoreError> {
    use crate::protocol::ClientKind;
    use crate::registry::{ConnInfo, Ctx};
    let f = core.0.handlers.requests["search.query"].f.clone();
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
    f(ctx, json!({ "text": text, "workspaceIds": workspace_ids })).await
}

async fn open_host(core: &crate::core::Core, workspaces: &[&str]) -> String {
    let conn = std::sync::Arc::new(crate::server::conn::ConnShared::new(1));
    let host = core.attach_host(None, None, conn).unwrap();
    core.set_host_workspaces(&host, workspaces.iter().map(|s| (*s).to_owned()).collect())
        .await;
    host
}

// 잡는 결함: 요청한 화면이 열지 않은(닫힌) 워크스페이스의 저장된 제목·대화까지 검색 결과로 돌려준다(spec/02 6.4절은 열린
// 워크스페이스만 대상). 열린 범위는 요청한 화면이 `host.workspaces.set`으로 알린 것이고 요청 id와의 교집합이다.
#[tokio::test]
async fn search_is_limited_to_workspaces_the_requesting_host_has_open() {
    let tmp = tempfile::tempdir().unwrap();
    let core = core_in(tmp.path());
    workspace(
        core.paths(),
        "w1",
        "A",
        json!([session("s1", Some("needle open"))]),
    );
    workspace(
        core.paths(),
        "w2",
        "B",
        json!([session("s2", Some("needle closed"))]),
    );
    std::fs::write(
        core.paths().turns_jsonl("w2"),
        jsonl(&[turn("t", "s2", "needle", "x")]),
    )
    .unwrap();
    let host = open_host(&core, &["w1"]).await;

    let out = request(&core, Some(&host), "needle", &["w1", "w2"])
        .await
        .unwrap();
    let ws: Vec<_> = out["sessions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["workspaceId"].as_str().unwrap())
        .collect();
    assert_eq!(ws, ["w1"]);
    assert!(out["conversations"].as_array().unwrap().is_empty());

    // 화면이 연 워크스페이스를 늘리면 그때부터 보인다.
    core.set_host_workspaces(&host, vec!["w1".into(), "w2".into()])
        .await;
    let out = request(&core, Some(&host), "needle", &["w1", "w2"])
        .await
        .unwrap();
    assert_eq!(out["sessions"].as_array().unwrap().len(), 2);
    assert_eq!(out["conversations"].as_array().unwrap().len(), 1);
}

// 잡는 결함: 화면이 아닌 연결(CLI·훅)이 `search.query`로 저장된 기록 전체를 읽는다. 열린 범위를 말해 줄 화면이 없으므로 거절한다.
#[tokio::test]
async fn search_from_a_non_host_connection_is_refused() {
    let tmp = tempfile::tempdir().unwrap();
    let core = core_in(tmp.path());
    workspace(
        core.paths(),
        "w1",
        "A",
        json!([session("s1", Some("needle"))]),
    );
    let e = request(&core, None, "needle", &["w1"]).await.unwrap_err();
    assert_eq!(e.kind, crate::error::ErrorKind::NotAllowed);
}

// 잡는 결함: 요청 처리기로 걸리지 않아 `search.query`가 알 수 없는 요청이 된다. 깨진 스냅샷·턴 줄이 검색 전체를 죽인다.
#[tokio::test]
async fn query_request_is_registered_and_survives_broken_files() {
    let tmp = tempfile::tempdir().unwrap();
    let core = core_in(tmp.path());
    assert!(core.0.handlers.requests.contains_key("search.query"));
    assert!(!core.0.handlers.requests["search.query"].mutating);
    workspace(core.paths(), "w1", "A", json!([session("s1", Some("zzz"))]));
    std::fs::write(core.paths().turns_jsonl("w1"), "{broken\n\n").unwrap();
    std::fs::write(core.paths().ir_json("w1"), "{").unwrap();
    std::fs::write(
        core.paths().archive_dir("w1").join("compressed_x.jsonl"),
        "not json\n",
    )
    .unwrap();
    let host = open_host(&core, &["w1"]).await;
    let out = request(&core, Some(&host), "zzz", &["w1"]).await.unwrap();
    assert_eq!(out["sessions"].as_array().unwrap().len(), 1);
    assert!(out["conversations"].as_array().unwrap().is_empty());
}
