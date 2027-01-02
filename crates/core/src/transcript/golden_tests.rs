//! 정답 대조(plan 3.2절): `tests/golden/transcript/*.json`과 같은지 본다. 정답은 TS 구현이 낸 동결본이다. 생성기
//! (`scripts/golden`)는 지웠다(이력 ed5627d).
//! 입력은 `tests/golden/transcript`의 `*.jsonl` 세 파일이다.
//!
//! 잡는 결함: 리더 셋·턴 마감·상한·cursor 규칙을 옮기다 지금 TS와 다른 턴·다른 바이트가 나온다(같은 transcript에서
//! 다른 `turns.jsonl`, 미완 꼬리에서 cursor가 앞으로 가거나 다음 읽기에서 이어지지 않음). 기대값은 TS 구현(독립 기준)이 낸 값.
//! 경우: 한 번에 읽기(상세도 셋 × 완료 신호 유무 × 원본·늘인 입력), 나눠 읽기(모든 자리에서 끊고 carry로 잇기),
//! 단계 읽기(줄을 하나씩 더하고 다음 줄 절반을 개행 없이 쓴 뒤 읽기, 마지막에 세션 끝).

use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use super::reader::{self, Carry, ReaderCtx};
use super::{Place, TickInput, js, tick_files};
use crate::harness::Harness;
use crate::types::AssistantDetail;

const FIXTURES: [&str; 3] = ["agy-transcript", "claude-basic", "codex-basic"];
const TEXT_KEYS: [&str; 4] = ["content", "text", "output", "arguments"];

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn load(name: &str) -> (Harness, String, Vec<Value>, Value) {
    let text = std::fs::read_to_string(
        repo().join(format!("crates/core/tests/golden/transcript/{name}.jsonl")),
    )
    .unwrap();
    let records = text
        .split('\n')
        .filter(|l| !l.is_empty())
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    let golden: Value = serde_json::from_str(
        &std::fs::read_to_string(
            repo().join(format!("crates/core/tests/golden/transcript/{name}.json")),
        )
        .unwrap(),
    )
    .unwrap();
    let harness = Harness::parse(golden["model"].as_str().unwrap()).unwrap();
    (harness, text, records, golden)
}

/// 정답 스크립트의 `stretch`와 같은 규칙.
fn stretch(v: &Value, key: &str, n: usize) -> Value {
    match v {
        Value::String(s) if TEXT_KEYS.contains(&key) => Value::String(s.repeat(n)),
        Value::Array(a) => Value::Array(a.iter().map(|x| stretch(x, key, n)).collect()),
        Value::Object(o) => Value::Object(
            o.iter()
                .map(|(k, x)| (k.clone(), stretch(x, k, n)))
                .collect(),
        ),
        v => v.clone(),
    }
}

fn detail(s: &str) -> AssistantDetail {
    serde_json::from_value(json!(s)).unwrap()
}

fn ctx(detail: AssistantDetail, turn_closed: bool) -> ReaderCtx {
    ReaderCtx {
        workspace_id: "w1".into(),
        session_id: "s1".into(),
        conversation: "s1".into(),
        detail,
        turn_closed,
    }
}

fn result_json(r: &reader::ConsumeResult) -> Value {
    json!({ "turns": r.turns, "carry": r.carry, "consumed": r.consumed })
}

#[test]
fn whole_reads_match_ts() {
    for name in FIXTURES {
        let (h, _, records, golden) = load(name);
        let n = golden["stretch"].as_u64().unwrap() as usize;
        let stretched: Vec<Value> = records.iter().map(|r| stretch(r, "", n)).collect();
        for case in golden["whole"].as_array().unwrap() {
            let input = if case["input"] == "fixture" {
                &records
            } else {
                &stretched
            };
            let c = ctx(
                detail(case["detail"].as_str().unwrap()),
                case["turnClosed"].as_bool().unwrap(),
            );
            let r = reader::consume(h, input, Carry::default(), &c);
            let mut got = result_json(&r);
            got["finalized"] = json!(reader::finalize_carry(&r.carry, h, &c));
            for k in ["turns", "carry", "consumed", "finalized"] {
                assert_eq!(
                    got[k], case[k],
                    "{name} {} {} closed={} — {k}",
                    case["input"], case["detail"], case["turnClosed"]
                );
            }
        }
    }
}

#[test]
fn split_reads_match_ts() {
    for name in FIXTURES {
        let (h, _, records, golden) = load(name);
        for case in golden["split"].as_array().unwrap() {
            let at = case["at"].as_u64().unwrap() as usize;
            let c = ctx(
                AssistantDetail::Compact,
                case["turnClosed"].as_bool().unwrap(),
            );
            let a = reader::consume(h, &records[..at], Carry::default(), &c);
            let first = result_json(&a);
            let b = reader::consume(h, &records[at..], a.carry, &c);
            assert_eq!(first, case["first"], "{name} at={at} 앞");
            assert_eq!(result_json(&b), case["second"], "{name} at={at} 뒤");
        }
    }
}

/// cursor 파일 글에서 값(`{ modelSessionId, offset }`)을 위치 숫자로 바꾼 글(옛 TS 형식).
fn offsets_only(v: Value) -> Value {
    let Value::String(text) = v else { return v };
    let mut m: serde_json::Map<String, Value> = serde_json::from_str(&text).unwrap();
    for x in m.values_mut() {
        if let Some(n) = x.get("offset") {
            *x = n.clone();
        }
    }
    Value::String(serde_json::to_string(&m).unwrap())
}

#[test]
fn stepwise_ticks_match_ts() {
    for name in FIXTURES {
        let (h, text, _, golden) = load(name);
        let lines: Vec<&str> = text.split('\n').filter(|l| !l.is_empty()).collect();
        for seq in golden["ticks"].as_array().unwrap() {
            let closed = seq["turnClosed"].as_bool().unwrap();
            let dir = tempfile::tempdir().unwrap();
            let transcript = dir.path().join("transcript.jsonl");
            let place = Place {
                turns: dir.path().join("turns.jsonl"),
                cursors: dir.path().join(".transcriptCursors.json"),
                sub: false,
            };
            let read = |p: &Path| std::fs::read_to_string(p).map_or(Value::Null, Value::String);
            let input = |finalize| TickInput {
                harness: h,
                transcript: &transcript,
                ctx: ctx(AssistantDetail::Compact, closed),
                finalize,
            };
            for (i, step) in seq["steps"].as_array().unwrap().iter().enumerate() {
                let k = i + 1;
                let next = lines.get(k).copied().unwrap_or("");
                let partial = js::head16(next, js::len16(next) / 2);
                std::fs::write(&transcript, format!("{}\n{partial}", lines[..k].join("\n")))
                    .unwrap();
                tick_files(&place, &input(false)).unwrap();
                assert_eq!(
                    read(&place.turns),
                    step["turns"],
                    "{name} closed={closed} {k}줄 turns"
                );
                // cursor는 대화 id를 함께 적는다(`{ modelSessionId, offset }`). 위치만 옛 TS와 견준다.
                assert_eq!(
                    offsets_only(read(&place.cursors)),
                    step["cursors"],
                    "{name} closed={closed} {k}줄 cursor"
                );
            }
            tick_files(&place, &input(true)).unwrap();
            assert_eq!(
                read(&place.turns),
                seq["finalizedTurns"],
                "{name} closed={closed} 세션 끝"
            );
        }
    }
}
