//! 정답 대조(plan 3.2절): `tests/golden/memory/*.json`과 같은지 본다. 정답은 TS 구현이 낸 동결본이다. 생성기
//! (`scripts/golden`)는 지웠다(이력 ed5627d).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use super::format::{parse_memory_file, type_str};
use super::migrate::{migrate_legacy, stamp_from_parts};
use super::store::{self, Side};
use super::write::{self, Op, WriteFields, WriteRequest};
use crate::paths::{HomeEnv, Paths};
use crate::types::MemoryScope;

fn golden(name: &str) -> Value {
    let p = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("tests/golden/memory/{name}"));
    serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap()
}

fn paths_in(dir: &Path) -> Paths {
    Paths::new(&HomeEnv::isolated(dir), false)
}

/// 폴더 아래 전부: 폴더는 `rel/` → null, 파일은 내용.
fn tree(dir: &Path) -> BTreeMap<String, Value> {
    fn walk(d: &Path, prefix: &str, out: &mut BTreeMap<String, Value>) {
        let Ok(rd) = std::fs::read_dir(d) else { return };
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            let rel = if prefix.is_empty() {
                name
            } else {
                format!("{prefix}/{name}")
            };
            if e.file_type().unwrap().is_dir() {
                out.insert(format!("{rel}/"), Value::Null);
                walk(&e.path(), &rel, out);
            } else {
                let text = String::from_utf8_lossy(&std::fs::read(e.path()).unwrap()).into_owned();
                out.insert(rel, Value::String(text));
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(dir, "", &mut out);
    out
}

fn as_tree(v: &Value) -> BTreeMap<String, Value> {
    v.as_object()
        .unwrap()
        .iter()
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect()
}

fn opt(v: &Value, key: &str) -> Option<String> {
    v.get(key).and_then(Value::as_str).map(str::to_owned)
}

fn fields_of(v: &Value) -> WriteFields {
    let f = v.get("fields").cloned().unwrap_or(json!({}));
    WriteFields {
        name: opt(&f, "name"),
        description: opt(&f, "description"),
        memory_type: opt(&f, "type"),
        body: opt(&f, "body"),
    }
}

fn request_of(v: &Value) -> WriteRequest {
    match v["op"].as_str().unwrap() {
        "add" => WriteRequest::Add {
            scope: opt(v, "scope"),
            fields: fields_of(v),
        },
        "update" => WriteRequest::Update {
            target: opt(v, "target"),
            fields: fields_of(v),
        },
        "delete" => WriteRequest::Delete {
            target: opt(v, "target"),
        },
        other => panic!("{other}"),
    }
}

fn scope_of(s: &str) -> MemoryScope {
    match s {
        "global" => MemoryScope::Global,
        "project" => MemoryScope::Project,
        other => panic!("{other}"),
    }
}

// 잡는 결함: 머리말 판정(BOM·CRLF·닫는 줄·줄 끝 글자·metadata 밖 칸)이 TS와 달라 같은 파일을 기억으로 읽거나 버린다.
#[test]
fn parse_matches_ts() {
    for case in golden("parse.json").as_array().unwrap() {
        let raw = case["raw"].as_str().unwrap();
        let got = parse_memory_file(raw).map(|f| {
            json!({
                "name": f.name,
                "description": f.description,
                "type": type_str(f.memory_type),
                "pinned": f.pinned,
                "body": f.body,
            })
        });
        assert_eq!(got.unwrap_or(Value::Null), case["parsed"], "{raw:?}");
    }
}

// 잡는 결함: 입력 검사(UTF-16 길이 경계, JS trim, 이름 모양, 칸 검사 순서)가 TS와 달라 받을 것을 거절하거나 거절 문구가 바뀐다.
#[test]
fn validate_matches_ts() {
    for case in golden("validate.json").as_array().unwrap() {
        let p = &case["payload"];
        let sides: Vec<Side> = p["sides"]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| Side {
                scope: scope_of(s["scope"].as_str().unwrap()),
                profile_id: s["profileId"].as_str().unwrap().to_owned(),
            })
            .collect();
        let got = match write::parse(request_of(p), &sides) {
            Err(e) => json!({ "error": e.message }),
            Ok(Op::Add { scope, input }) => json!({ "ok": {
                "op": "add",
                "scope": super::format::scope_str(scope),
                "name": input.name,
                "description": input.description,
                "type": type_str(input.memory_type),
                "body": input.body,
            }}),
            Ok(Op::Update { target, patch }) => {
                let mut o = json!({ "op": "update", "target": target });
                if let Some(v) = patch.name {
                    o["name"] = json!(v);
                }
                if let Some(v) = patch.description {
                    o["description"] = json!(v);
                }
                if let Some(v) = patch.memory_type {
                    o["type"] = json!(type_str(v));
                }
                if let Some(v) = patch.body {
                    o["body"] = json!(v);
                }
                json!({ "ok": o })
            }
            Ok(Op::Delete { target }) => json!({ "ok": { "op": "delete", "target": target } }),
        };
        let want = match case.get("error") {
            Some(e) => json!({ "error": e }),
            None => json!({ "ok": case["ok"] }),
        };
        assert_eq!(got, want, "{p}");
    }
}

// 잡는 결함: 기억 30여 개(한글·긴 본문·고정·유형별·이름 겹침)를 쓰고 고치고 지운 결과의 파일·목차 바이트가 TS와 다르다.
// 거절된 쓰기가 파일을 바꾼다.
#[test]
fn store_scene_matches_ts() {
    let g = golden("store-scene.json");
    let now = g["now"].as_str().unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let paths = paths_in(tmp.path());
    let global = paths.global_dir();
    let sides = vec![
        Side::global(),
        Side::project(g["sides"]["project"].as_str().unwrap()),
    ];
    let side = |s: &str| sides[usize::from(s == "project")].clone();
    let read_index = |s: &Side| {
        std::fs::read_to_string(s.index_path(&paths))
            .map(Value::String)
            .unwrap_or(Value::Null)
    };
    for step in g["steps"].as_array().unwrap() {
        let before = tree(&global);
        let result: Result<Option<String>, String> = match step["op"].as_str().unwrap() {
            "seed" => {
                let file = side(step["scope"].as_str().unwrap())
                    .docs_dir(&paths)
                    .join(step["file"].as_str().unwrap());
                std::fs::create_dir_all(file.parent().unwrap()).unwrap();
                std::fs::write(&file, step["content"].as_str().unwrap()).unwrap();
                Ok(None)
            }
            "pin" => store::set_pinned(
                &paths,
                &side(step["scope"].as_str().unwrap()),
                step["name"].as_str().unwrap(),
                step["pinned"].as_bool().unwrap(),
            )
            .map(|_| None)
            .map_err(|e| e.message),
            _ => write::parse(request_of(step), &sides)
                .and_then(|op| write::apply(&paths, &sides, op, now))
                .map(Some)
                .map_err(|e| e.message),
        };
        match (&result, step.get("error")) {
            (Err(e), Some(want)) => {
                assert_eq!(e, want.as_str().unwrap(), "{step}");
                assert_eq!(tree(&global), before, "거절인데 파일이 바뀌었다: {step}");
            }
            (Ok(out), None) => assert_eq!(
                out.as_deref().map(Value::from).unwrap_or(Value::Null),
                step["ok"],
                "{step}"
            ),
            _ => panic!("결과가 다르다: {result:?} / {step}"),
        }
        assert_eq!(read_index(&sides[0]), step["indexes"]["global"], "{step}");
        assert_eq!(read_index(&sides[1]), step["indexes"]["project"], "{step}");
    }
    assert_eq!(tree(&global), as_tree(&g["final"]));
}

// 잡는 결함: `workspaces.json`이 사라진 경로를 남기거나, 같은 목록인데 다시 써서 바이트가 바뀌거나, 깨진 파일에서 멈춘다.
#[test]
fn workspaces_json_matches_ts() {
    let g = golden("workspaces.json");
    let base = tempfile::tempdir().unwrap();
    let b = base.path().to_string_lossy().into_owned();
    for r in g["repos"].as_array().unwrap() {
        std::fs::create_dir_all(base.path().join(r.as_str().unwrap())).unwrap();
    }
    let unmask = |s: &str| s.replace("<base>", &b);
    for s in g["scenes"].as_array().unwrap() {
        let name = s["name"].as_str().unwrap();
        let paths = paths_in(&base.path().join(format!("store-{name}")));
        let file = paths.project_workspaces_json("acme");
        if let Some(before) = s["before"].as_str() {
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(&file, unmask(before)).unwrap();
        }
        for r in s["record"].as_array().unwrap() {
            store::record_project_workspace(&paths, "acme", &unmask(r.as_str().unwrap())).unwrap();
        }
        let after = std::fs::read_to_string(&file)
            .map(|t| Value::String(t.replace(&b, "<base>")))
            .unwrap_or(Value::Null);
        assert_eq!(after, s["after"], "{name}");
    }
}

// 잡는 결함: 옛 형식 이전에서 이름 배정(해시·dup·번호, 전역 먼저, 프로젝트별 겹침), 유형 대응, 고정·설명·본문 옮기기,
// 빈 분류 폴더·제안 폴더 지우기, 백업 폴더 이름과 내용, 목차가 TS와 다르다. 두 번째 실행이 파일을 바꾼다.
#[test]
fn migrate_scene_matches_ts() {
    let g = golden("migrate-scene.json");
    let stamp = g["stamp"].as_str().unwrap();
    assert_eq!(stamp_from_parts(2026, 1, 2, 3, 4, 5), stamp);
    let tmp = tempfile::tempdir().unwrap();
    let paths = paths_in(tmp.path());
    let global = paths.global_dir();
    for (rel, content) in g["input"].as_object().unwrap() {
        let p: PathBuf = global.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, content.as_str().unwrap()).unwrap();
    }
    let first = migrate_legacy(&paths, stamp).unwrap();
    assert_eq!(
        first.migrated as u64,
        g["first"]["migrated"].as_u64().unwrap()
    );
    assert_eq!(
        first
            .backup_dir
            .unwrap()
            .strip_prefix(&global)
            .unwrap()
            .to_string_lossy(),
        g["first"]["backupDir"].as_str().unwrap()
    );
    let after = tree(&global);
    assert_eq!(after, as_tree(&g["after"]));

    let second = migrate_legacy(&paths, "20990101-000000").unwrap();
    assert_eq!((second.migrated, second.backup_dir), (0, None));
    assert_eq!(tree(&global), after);
}

// 잡는 결함(검토 2-3 첫째): 이전이 새 파일을 쓴 직후·옛 파일을 지운 직후·목차 갱신 전에 끊기면, 다음 기동이 같은 기억에
// 이름을 하나 더 배정해 복제하거나 목차·빈 폴더 정리를 영영 빠뜨린다. 끊긴 뒤 다시 돌린 결과가 한 번에 끝낸 결과와 같아야 한다.
#[test]
fn interrupted_migration_resumes_to_same_result() {
    use super::migrate::{Stop, migrate_with};
    let g = golden("migrate-scene.json");
    let stamp = g["stamp"].as_str().unwrap();
    let n = g["first"]["migrated"].as_u64().unwrap() as usize;
    let mut wrong = vec![];
    for at in [
        Stop::AfterWrite(0),
        Stop::AfterWrite(n / 2),
        Stop::AfterRemove(0),
        Stop::AfterRemove(n - 1),
        Stop::BeforeIndex,
        Stop::AfterCleanup,
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let paths = paths_in(tmp.path());
        let global = paths.global_dir();
        for (rel, content) in g["input"].as_object().unwrap() {
            let p: PathBuf = global.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, content.as_str().unwrap()).unwrap();
        }
        assert!(migrate_with(&paths, stamp, &|s| s == at).is_err());
        migrate_legacy(&paths, "20990101-000000").unwrap();
        if tree(&global) != as_tree(&g["after"]) {
            wrong.push(at);
        }
    }
    assert!(wrong.is_empty(), "다시 돌린 결과가 다른 지점: {wrong:?}");
}
