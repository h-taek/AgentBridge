//! 정답 대조(plan 3.2절): 동결한 `tests/golden/cli/`와 같은지 본다. 정답을 만든 생성기(`scripts/golden`)는 지웠다(이력 ed5627d). 정답은 동결본이다.
//! 장면(`scenes.json`)의 파일을 임시 저장소에 쓰고 명령마다 표준 출력·표준 오류·종료 코드를 대조한다.

use std::path::Path;

use serde_json::Value;

use super::tests::{core_in, run};
use crate::memory::store::{self};
use crate::types::MemoryScope;

fn golden(name: &str) -> Value {
    let p = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("tests/golden/cli/{name}"));
    serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap()
}

/// 프로젝트 기억 폴더의 이름은 경로에서 나오고 정답의 것은 macOS 경로의 값이다. 이 운영체제의 이름으로 바꿔 쓴다.
fn write_scene(root: &Path, scenes: &Value, scene: &Value) {
    let golden_key = scenes["projectKey"].as_str().unwrap();
    let key = crate::git_remote::profile_id_for_path(Path::new("/ab-golden/no-such-repo"));
    for (rel, text) in scene["files"].as_object().unwrap() {
        let f = root.join(rel.replace(golden_key, &key));
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        std::fs::write(f, text.as_str().unwrap()).unwrap();
    }
}

fn strip_at(line: &str) -> Value {
    let mut v: Value = serde_json::from_str(line).unwrap();
    v.as_object_mut().unwrap().remove("at");
    v
}

/// TS와 다른 곳(spec이 바꾼 곳). README의 예외 목록과 같다: 장면 이름, 명령 → 이 구현의 출력(표준 출력 + 표준 오류)이
/// 가져야 할 조건.
fn exception(scene: &str, argv: &[String]) -> Option<fn(&str) -> bool> {
    match (scene, argv.join(" ").as_str()) {
        // 값이 없는 `--last`는 정수 오류가 아니라 '값이 없다'(spec/02 4.1절).
        (_, "turns --last") => Some(|out| out == "ergane: --last에 값이 없다\n"),
        // 요약이 없고 스냅샷만 있으면 스냅샷의 요약을 보인다(spec/03 5.3절 irSource 'snapshot').
        ("snapshot-only", "context") => Some(|out| {
            out.starts_with("## 작업 상태 (압축된 맥락)\n\n2026-01-01T00:05:00.000Z까지의 대화를 압축한 상태다. 그 뒤 쌓인 턴은 없다.\n\n### Intent\ngoal: (unset)\n")
        }),
        _ => None,
    }
}

// 잡는 결함: 읽기 명령의 출력이 TS와 한 글자라도 달라 에이전트가 읽는 맥락이 바뀐다(절 자르기 개수, 빈 절 문구, 들여쓰기,
// 종료 코드, 끝 개행).
#[tokio::test]
async fn read_commands_match_ts_golden() {
    let scenes = golden("scenes.json");
    let expected = golden("expected.json");
    let ws_id = scenes["workspaceId"].as_str().unwrap();
    for (scene, exp) in scenes["scenes"]
        .as_array()
        .unwrap()
        .iter()
        .zip(expected["scenes"].as_array().unwrap())
    {
        let name = scene["name"].as_str().unwrap();
        assert_eq!(name, exp["name"].as_str().unwrap());
        let tmp = tempfile::tempdir().unwrap();
        let core = core_in(tmp.path());
        write_scene(core.paths().root(), &scenes, scene);
        let ws_dir = core.paths().workspace_dir(ws_id);
        for case in exp["cases"].as_array().unwrap() {
            let argv: Vec<String> = case["argv"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_str().unwrap().to_owned())
                .collect();
            let argv_ref: Vec<&str> = argv.iter().map(String::as_str).collect();
            let got = run(&core, &ws_dir, ws_id, Some("s1"), &argv_ref).await;
            let at = format!("{name}: {argv:?}");
            if let Some(check) = exception(name, &argv) {
                let out = format!("{}{}", got.stdout, got.stderr);
                assert!(check(&out), "{at}\n{out}");
                assert_eq!(
                    got.exit_code,
                    if got.stderr.is_empty() { 0 } else { 2 },
                    "{at}"
                );
                continue;
            }
            assert_eq!(got.stdout, case["stdout"].as_str().unwrap(), "{at}");
            assert_eq!(got.stderr, case["stderr"].as_str().unwrap(), "{at}");
            assert_eq!(
                i64::from(got.exit_code),
                case["exitCode"].as_i64().unwrap(),
                "{at}"
            );
        }

        // `memory read`가 남긴 읽기 기록: 시각만 빼고 같고, 시각은 ISO 8601 UTC 밀리초다.
        let log = std::fs::read_to_string(core.paths().memory_reads_jsonl()).ok();
        match (log.as_deref(), exp["memoryReads"].as_str()) {
            (None, None) => {}
            (Some(got), Some(want)) => {
                let (g, w): (Vec<_>, Vec<_>) = (got.lines().collect(), want.lines().collect());
                assert_eq!(g.len(), w.len(), "{name}: 읽기 기록 줄 수");
                for (g, w) in g.iter().zip(&w) {
                    assert_eq!(strip_at(g), strip_at(w), "{name}");
                    let at = serde_json::from_str::<Value>(g).unwrap()["at"]
                        .as_str()
                        .unwrap()
                        .to_owned();
                    assert!(
                        at.len() == 24 && at.ends_with('Z') && at.as_bytes()[10] == b'T',
                        "{name}: {at}"
                    );
                }
            }
            (got, want) => panic!("{name}: 읽기 기록 있음 여부가 다르다 {got:?} / {want:?}"),
        }
    }
}

// 정답이 macOS 경로의 값이라 macOS에서만 견준다. Windows에는 TS가 남긴 기억이 없다.
// 잡는 결함: 프로젝트 기억 폴더의 키가 TS와 달라 같은 저장소의 기억이 다른 폴더에서 읽힌다.
#[cfg(unix)]
#[tokio::test]
async fn project_key_matches_ts() {
    let scenes = golden("scenes.json");
    let tmp = tempfile::tempdir().unwrap();
    let core = core_in(tmp.path());
    let ws_id = scenes["workspaceId"].as_str().unwrap();
    write_scene(core.paths().root(), &scenes, &scenes["scenes"][0]);
    let key =
        crate::memory::project_key_for_workspace_dir(&core, &core.paths().workspace_dir(ws_id))
            .await;
    assert_eq!(key.as_deref(), scenes["projectKey"].as_str());
}

// 잡는 결함: 읽기 기록 한 줄의 글자 모양(키 순서·구분)이 TS와 달라 기록을 읽는 쪽이 못 읽는다. 시각을 고정해 바이트로 대조한다.
#[test]
fn read_log_line_bytes_match_ts_with_fixed_time() {
    let expected = golden("expected.json");
    let fixed = expected["fixedAt"].as_str().unwrap();
    let want = expected["scenes"][0]["memoryReads"].as_str().unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let paths = crate::paths::Paths::new(&crate::paths::HomeEnv::isolated(tmp.path()), false);
    for (name, scope) in [
        ("feedback-style", MemoryScope::Global),
        ("release-flow", MemoryScope::Project),
        ("user-role", MemoryScope::Global),
    ] {
        store::append_read_log(&paths, name, scope, fixed);
    }
    assert_eq!(
        std::fs::read_to_string(paths.memory_reads_jsonl()).unwrap(),
        want
    );
}
