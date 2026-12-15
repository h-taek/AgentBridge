//! 메시지 타입의 TS 생성물과 직렬화 견본.
//!
//! - `generated_ts_is_current`: `packages/ui/src/protocol/`이 Rust 정의에서 만든 것과 같은가. 다르면
//!   `AGENTBRIDGE_UPDATE_PROTOCOL=1 cargo test -p agentbridge-core --test protocol`로 다시 만든다.
//! - `serialization_samples`: 직렬화 견본을 `tests/protocol_samples/`에 쓴다. `scripts/check-protocol.mjs`가
//!   이 견본을 생성된 TS 타입으로 검사하고 값(정수가 number, 선택 칸 생략)을 본다.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use agentbridge_core::error::{CoreError, ErrorKind};
use agentbridge_core::harness::Harness;
use agentbridge_core::protocol::*;
use agentbridge_core::settings::{SettingsError, SettingsValues};
use agentbridge_core::types::*;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn read_dir_ts(dir: &Path) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.ends_with(".ts") {
                out.insert(name, std::fs::read_to_string(e.path()).unwrap());
            }
        }
    }
    out
}

// 잡는 결함: Rust 메시지 타입을 바꾸고 TS 생성물을 다시 만들지 않아 화면이 옛 모양으로 보낸다.
#[test]
fn generated_ts_is_current() {
    let tmp = tempfile::tempdir().unwrap();
    export_ts(tmp.path()).unwrap();
    let fresh = read_dir_ts(tmp.path());
    let target = repo().join("packages/ui/src/protocol");
    if std::env::var_os("AGENTBRIDGE_UPDATE_PROTOCOL").is_some() {
        std::fs::create_dir_all(&target).unwrap();
        for old in read_dir_ts(&target).keys() {
            std::fs::remove_file(target.join(old)).unwrap();
        }
        for (name, body) in &fresh {
            std::fs::write(target.join(name), body).unwrap();
        }
        return;
    }
    let committed = read_dir_ts(&target);
    let differ: Vec<&String> = fresh
        .keys()
        .chain(committed.keys())
        .filter(|k| fresh.get(*k) != committed.get(*k))
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect();
    assert!(
        differ.is_empty(),
        "packages/ui/src/protocol이 Rust 정의와 다르다: {differ:?}. AGENTBRIDGE_UPDATE_PROTOCOL=1 cargo test -p agentbridge-core --test protocol 로 다시 만든다"
    );
}

struct Sample {
    name: &'static str,
    ts_type: &'static str,
    value: Value,
    numbers: Vec<Vec<&'static str>>,
    absent: Vec<Vec<&'static str>>,
    nulls: Vec<Vec<&'static str>>,
}

/// 직렬화하고, 다시 읽어 같은 값이 되는지 본다(화면이 보낸 같은 모양을 core가 읽을 수 있어야 한다).
fn ser<T: Serialize + DeserializeOwned + PartialEq + std::fmt::Debug>(v: &T) -> Value {
    let j = serde_json::to_value(v).unwrap();
    let back: T = serde_json::from_value(j.clone()).unwrap();
    assert_eq!(&back, v, "왕복 직렬화가 같지 않다");
    j
}

fn samples() -> Vec<Sample> {
    let meta = SessionMeta {
        session_id: "s1".into(),
        model: Harness::Codex,
        model_session_id: None,
        created_at: "2026-12-16T00:00:00.000Z".into(),
        closed_at: None,
        title: None,
        pending_harness_title: None,
        kind: Some(SessionKind::Cli),
        shell: None,
        last_chatted_at: None,
        sub_model: None,
        sub_effort: None,
        parent_session_id: None,
        agent_name: None,
        last_opened_at: None,
        cleaned_at: None,
        merged_at: None,
        round_kept_at: None,
        board_hidden_at: None,
    };
    let turn = TurnRecord {
        id: "codex:t#1".into(),
        workspace_id: "app-1a2b".into(),
        session_id: "s1".into(),
        model: Harness::Codex,
        started_at: "2026-12-16T00:00:00.000Z".into(),
        completed_at: "2026-12-16T00:00:01.000Z".into(),
        user: "hi".into(),
        user_bytes: 2,
        assistant_body: "ok".into(),
        assistant_body_bytes: 2,
        tool_calls: vec![TurnToolCall { tool: "shell".into(), arg: "ls".into(), summary: None }],
    };
    let mismatch = CoreError::new(ErrorKind::VersionMismatch, "버전이 다르다")
        .with_core_version("0.12.2")
        .with_running_sessions(3);
    vec![
        Sample {
            name: "event_session_output",
            ts_type: "P.Event",
            value: ser(&Event::SessionOutput(SessionOutputParams {
                session_id: "s1".into(),
                seq: 42,
                data_base64: "aGk=".into(),
            })),
            numbers: vec![vec!["params", "seq"]],
            absent: vec![],
            nulls: vec![],
        },
        Sample {
            name: "event_notice",
            ts_type: "P.Event",
            value: ser(&Event::Notice(NoticeEvent {
                notice_id: "notice-1".into(),
                kind: NoticeKind::RefineFailed,
                harness: None,
                message: "요약 실패".into(),
                actions: None,
            })),
            numbers: vec![],
            absent: vec![vec!["params", "harness"], vec!["params", "actions"]],
            nulls: vec![],
        },
        Sample {
            name: "event_board_changed",
            ts_type: "P.Event",
            value: ser(&Event::BoardChanged),
            numbers: vec![],
            absent: vec![vec!["params"]],
            nulls: vec![],
        },
        Sample {
            name: "hello_result_cli",
            ts_type: "P.RequestResult<\"hello\">",
            value: ser(&HelloResult { core_version: "0.12.2".into(), protocol: 1, host_id: None, running_sessions: 0 }),
            numbers: vec![vec!["protocol"], vec!["runningSessions"]],
            absent: vec![vec!["hostId"]],
            nulls: vec![],
        },
        Sample {
            name: "rpc_error_version_mismatch",
            ts_type: "P.RpcError",
            value: ser(&RpcError::from(&mismatch)),
            numbers: vec![vec!["code"], vec!["data", "runningSessions"]],
            absent: vec![],
            nulls: vec![],
        },
        Sample {
            name: "session_list",
            ts_type: "P.RequestResult<\"session.list\">",
            value: ser(&vec![SessionListItem {
                meta: meta.clone(),
                running: true,
                activity: SessionActivity::Running,
                cwd: "/w/app".into(),
                viewers: 2,
            }]),
            numbers: vec![vec!["0", "viewers"]],
            absent: vec![vec!["0", "title"], vec!["0", "parentSessionId"]],
            nulls: vec![vec!["0", "modelSessionId"], vec!["0", "closedAt"]],
        },
        Sample {
            name: "session_create_shell",
            ts_type: "P.RequestParams<\"session.create\">",
            value: ser(&SessionCreateParams {
                workspace_path: "/w/app".into(),
                kind: SessionKind::Shell,
                harness: None,
                model: None,
                effort: None,
                title: None,
                prompt: None,
                shell: Some("/bin/zsh".into()),
                cols: 120,
                rows: 40,
            }),
            numbers: vec![vec!["cols"], vec!["rows"]],
            absent: vec![vec!["harness"], vec!["prompt"]],
            nulls: vec![],
        },
        Sample {
            name: "settings_get",
            ts_type: "P.RequestResult<\"settings.get\">",
            value: ser(&SettingsGetResult {
                values: SettingsValues::default(),
                errors: vec![SettingsError { key: None, message: "깨졌다".into() }],
            }),
            numbers: vec![vec!["values", "memory.maxArchiveSnapshots"]],
            absent: vec![vec!["errors", "0", "key"]],
            nulls: vec![],
        },
        Sample {
            name: "context_get_none",
            ts_type: "P.RequestResult<\"context.get\">",
            value: ser(&ContextGetResult {
                ir: None,
                ir_source: IrSource::None,
                turns: vec![turn],
                snapshots: vec![],
                hooks: vec![HookIssue {
                    harness: Harness::Agy,
                    kind: HookIssueKind::Install,
                    reason: "설치 실패".into(),
                }],
            }),
            numbers: vec![vec!["turns", "0", "userBytes"]],
            absent: vec![vec!["ir"], vec!["turns", "0", "toolCalls", "0", "summary"]],
            nulls: vec![],
        },
        Sample {
            name: "monitor_list",
            ts_type: "P.RequestResult<\"monitor.list\">",
            value: ser(&MonitorListResult {
                items: vec![
                    MonitorItem {
                        key: "load".into(),
                        title: "부하".into(),
                        body: MonitorBody::Line {
                            series: vec![MonitorSeries { label: "cpu".into(), points: vec![(0.0, 1.5), (1.0, 2.5)] }],
                            x_label: None,
                            y_label: Some("%".into()),
                        },
                        updated_at: "2026-12-16T00:00:00.000Z".into(),
                    },
                    MonitorItem {
                        key: "dl".into(),
                        title: "받기".into(),
                        body: MonitorBody::Progress { value: 3.0, max: 10.0, label: None },
                        updated_at: "2026-12-16T00:00:00.000Z".into(),
                    },
                ],
            }),
            numbers: vec![vec!["items", "1", "max"]],
            absent: vec![vec!["items", "0", "xLabel"], vec!["items", "1", "label"]],
            nulls: vec![],
        },
        Sample {
            name: "hook_event_params",
            ts_type: "P.RequestParams<\"hook.event\">",
            value: ser(&HookEventParams {
                agent: Harness::Codex,
                event: "Stop".into(),
                stdin: "{}".into(),
                env: HookEnv { codex_thread_id: Some("t1".into()), antigravity_conversation_id: None },
            }),
            numbers: vec![],
            absent: vec![vec!["env", "ANTIGRAVITY_CONVERSATION_ID"]],
            nulls: vec![],
        },
        Sample {
            name: "hook_output_claude_start",
            ts_type: "P.RequestResult<\"hook.event\">",
            value: ser(&HookOutput::empty_for(Harness::Claude, "UserPromptSubmit")),
            numbers: vec![],
            absent: vec![vec!["decision"]],
            nulls: vec![],
        },
        Sample {
            name: "usage_get",
            ts_type: "P.RequestResult<\"usage.get\">",
            value: ser(&UsageResult {
                snapshots: vec![UsageSnapshot {
                    cli: Harness::Claude,
                    plan_name: None,
                    windows: vec![UsageWindow { id: UsageWindowId::Session, used_percent: 12.5, resets_at: None }],
                    groups: None,
                    fetched_at: 1_765_843_200_000,
                    status: UsageStatus::Ok,
                }],
            }),
            numbers: vec![vec!["snapshots", "0", "fetchedAt"]],
            absent: vec![vec!["snapshots", "0", "groups"]],
            nulls: vec![vec!["snapshots", "0", "planName"], vec!["snapshots", "0", "windows", "0", "resetsAt"]],
        },
    ]
}

#[test]
fn serialization_samples() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/protocol_samples");
    std::fs::create_dir_all(&dir).unwrap();
    for s in samples() {
        let file = json!({
            "type": s.ts_type,
            "value": s.value,
            "numbers": s.numbers,
            "absent": s.absent,
            "nulls": s.nulls,
        });
        let mut body = serde_json::to_string_pretty(&file).unwrap();
        body.push('\n');
        let path = dir.join(format!("{}.json", s.name));
        if std::fs::read_to_string(&path).ok().as_deref() != Some(body.as_str()) {
            std::fs::write(&path, body).unwrap();
        }
    }
}
