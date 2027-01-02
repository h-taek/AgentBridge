//! 메시지 타입의 TS 생성물과 직렬화 견본.
//!
//! - `generated_ts_is_current`: `packages/ui/src/protocol/`이 Rust 정의에서 만든 것과 같은가. 다르면
//!   `ERGANE_UPDATE_PROTOCOL=1 cargo test -p ergane-core --test protocol`로 다시 만든다.
//! - `serialization_samples`: 실제 송신 경로(`codec::encode_event`·`encode_reply`·`encode_request`)로 만든 줄을
//!   견본으로 만든다. `ERGANE_SAMPLES_OUT=<폴더>`면 그 폴더에 쓰고(`scripts/check-protocol.mjs`가 실행마다 이것으로
//!   새 견본을 받아 TS 타입·봉투·값을 검사한다), `ERGANE_UPDATE_PROTOCOL=1`이면 `tests/protocol_samples/`를 다시 쓰고,
//!   둘 다 없으면 저장소 견본과 같은지만 본다(덮어쓰지 않는다).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use ergane_core::error::{CoreError, ErrorKind};
use ergane_core::harness::Harness;
use ergane_core::protocol::codec::{encode_event, encode_reply, encode_request};
use ergane_core::protocol::*;
use ergane_core::settings::{SettingsError, SettingsValues};
use ergane_core::types::*;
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
    if std::env::var_os("ERGANE_UPDATE_PROTOCOL").is_some() {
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
        fresh
            .iter()
            .all(|(_, body)| body.lines().all(|l| l == l.trim_end())),
        "생성물에 줄 끝 공백이 있다"
    );
    assert!(
        differ.is_empty(),
        "packages/ui/src/protocol이 Rust 정의와 다르다: {differ:?}. ERGANE_UPDATE_PROTOCOL=1 cargo test -p ergane-core --test protocol 로 다시 만든다"
    );
}

/// 견본 하나. `line`은 보낼 줄 그대로(봉투 포함), `payload`는 그중 TS 타입으로 검사할 부분이다.
/// `integers`·`absent`·`nulls`의 경로는 `payload` 기준이다.
struct Sample {
    name: &'static str,
    kind: &'static str,
    ts_type: String,
    line: Value,
    integers: Vec<Vec<&'static str>>,
    absent: Vec<Vec<&'static str>>,
    nulls: Vec<Vec<&'static str>>,
}

fn line_value(bytes: &[u8]) -> Value {
    assert_eq!(bytes.last(), Some(&b'\n'), "줄은 개행으로 끝난다");
    serde_json::from_slice(bytes).unwrap()
}

fn event(name: &'static str, ev: Event) -> Sample {
    let back: Event = serde_json::from_value(serde_json::to_value(&ev).unwrap()).unwrap();
    assert_eq!(back, ev, "왕복 직렬화가 같지 않다");
    Sample {
        name,
        kind: "event",
        ts_type: "P.Event".into(),
        line: line_value(&encode_event(&ev).unwrap()),
        integers: vec![],
        absent: vec![],
        nulls: vec![],
    }
}

fn reply<T: Serialize + DeserializeOwned + PartialEq + std::fmt::Debug>(
    name: &'static str,
    method: &str,
    v: &T,
) -> Sample {
    Sample {
        name,
        kind: "reply",
        ts_type: format!("P.RequestResult<\"{method}\">"),
        line: line_value(&encode_reply(&json!(7), Ok(ser(v)))),
        integers: vec![],
        absent: vec![],
        nulls: vec![],
    }
}

fn request<T: Serialize + DeserializeOwned + PartialEq + std::fmt::Debug>(
    name: &'static str,
    method: &str,
    v: &T,
) -> Sample {
    Sample {
        name,
        kind: "request",
        ts_type: format!("P.RequestParams<\"{method}\">"),
        line: line_value(&encode_request(7, method, &ser(v))),
        integers: vec![],
        absent: vec![],
        nulls: vec![],
    }
}

fn error(name: &'static str, e: &CoreError) -> Sample {
    Sample {
        name,
        kind: "error",
        ts_type: "P.RpcError".into(),
        line: line_value(&encode_reply(&json!(7), Err(RpcError::from(e)))),
        integers: vec![],
        absent: vec![],
        nulls: vec![],
    }
}

impl Sample {
    fn ints(mut self, p: &[&[&'static str]]) -> Self {
        self.integers = p.iter().map(|x| x.to_vec()).collect();
        self
    }
    fn absent(mut self, p: &[&[&'static str]]) -> Self {
        self.absent = p.iter().map(|x| x.to_vec()).collect();
        self
    }
    fn nulls(mut self, p: &[&[&'static str]]) -> Self {
        self.nulls = p.iter().map(|x| x.to_vec()).collect();
        self
    }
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
        model: Some(Harness::Codex),
        model_session_id: None,
        hermes_home: None,
        launch_args: None,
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
        agent_role: None,
        isolated: None,
        last_opened_at: None,
        cleaned_at: None,
        merged_at: None,
        round_kept_at: None,
        board_hidden_at: None,
        pinned_at: None,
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
        tool_calls: vec![TurnToolCall {
            tool: "shell".into(),
            arg: "ls".into(),
            summary: None,
        }],
    };
    let mismatch = CoreError::new(ErrorKind::VersionMismatch, "버전이 다르다")
        .with_core_version("0.12.2")
        .with_running_sessions(3);
    let closing = CoreError::closing().with_close_reason(CloseReason::Idle);
    vec![
        event(
            "event_workspace_release",
            Event::WorkspaceRelease(WorkspaceReleaseParams {
                request_id: "r1".into(),
                workspace_id: "w1".into(),
                phase: ReleasePhase::Save,
            }),
        ),
        request(
            "request_workspace_released",
            "workspace.released",
            &WorkspaceReleasedParams {
                request_id: "r1".into(),
                unsaved: vec!["a.ts".into()],
            },
        ),
        event(
            "event_browser_command",
            Event::BrowserCommand(BrowserCommandParams {
                request_id: "r1".into(),
                session_id: "s1".into(),
                workspace_id: "w1".into(),
                argv: vec!["tabs".into()],
            }),
        ),
        request(
            "request_browser_result",
            "browser.result",
            &BrowserResultParams {
                request_id: "r1".into(),
                exit_code: 2,
                stdout: "out".into(),
                stderr: "err".into(),
            },
        )
        .ints(&[&["exitCode"]]),
        event(
            "event_session_output",
            Event::SessionOutput(SessionOutputParams {
                session_id: "s1".into(),
                seq: 42,
                data_base64: "aGk=".into(),
            }),
        )
        .ints(&[&["params", "seq"]]),
        event(
            "event_notice",
            Event::Notice(NoticeEvent {
                notice_id: "notice-1".into(),
                kind: NoticeKind::CliNotFound,
                harness: Some(Harness::Claude),
                message: "claude CLI를 찾을 수 없다".into(),
                text: Some(Text::new("cli.not-found", [("harness", "claude".into())])),
                actions: None,
            }),
        )
        .absent(&[&["params", "actions"]]),
        event("event_board_changed", Event::BoardChanged).absent(&[&["params"]]),
        reply(
            "hello_result_cli",
            "hello",
            &HelloResult {
                core_version: "0.12.2".into(),
                protocol: 1,
                host_id: None,
                scratchpad_path: None,
                running_sessions: 0,
                platform: None,
            },
        )
        .ints(&[&["protocol"], &["runningSessions"]])
        .absent(&[&["hostId"], &["scratchpadPath"], &["platform"]]),
        error("rpc_error_version_mismatch", &mismatch)
            .ints(&[&["code"], &["data", "runningSessions"]]),
        error("rpc_error_closing_idle", &closing).ints(&[&["code"]]),
        reply(
            "session_list",
            "session.list",
            &vec![SessionListItem {
                meta: meta.clone(),
                running: true,
                activity: SessionActivity::Running,
                cwd: "/w/app".into(),
                viewers: 2,
            }],
        )
        .ints(&[&["0", "viewers"]])
        .absent(&[&["0", "title"], &["0", "parentSessionId"]])
        .nulls(&[&["0", "modelSessionId"], &["0", "closedAt"]]),
        request(
            "session_create_shell",
            "session.create",
            &SessionCreateParams {
                workspace_path: "/w/app".into(),
                kind: SessionKind::Shell,
                harness: None,
                model: None,
                effort: None,
                title: None,
                prompt: None,
                files: None,
                shell: Some("/bin/zsh".into()),
                cols: 120,
                rows: 40,
            },
        )
        .ints(&[&["cols"], &["rows"]])
        .absent(&[&["harness"], &["prompt"]]),
        reply(
            "settings_get",
            "settings.get",
            &SettingsGetResult {
                values: SettingsValues::default(),
                errors: vec![SettingsError {
                    key: None,
                    message: "깨졌다".into(),
                    text: None,
                }],
            },
        )
        .ints(&[&["values", "memory.maxArchiveSnapshots"]])
        .absent(&[&["errors", "0", "key"]]),
        reply(
            "context_get_none",
            "context.get",
            &ContextGetResult {
                ir: None,
                ir_source: IrSource::None,
                turns: vec![turn],
                snapshots: vec![],
                hooks: vec![HookIssue {
                    harness: Harness::Agy,
                    kind: HookIssueKind::Install,
                    reason: "설치 실패".into(),
                    text: None,
                }],
            },
        )
        .ints(&[&["turns", "0", "userBytes"]])
        .absent(&[&["ir"], &["turns", "0", "toolCalls", "0", "summary"]]),
        reply(
            "graph_file",
            "graph.file",
            &GraphFileResult {
                functions: vec![GraphFunction {
                    name: "run".into(),
                    line: 3,
                }],
                calls: vec![GraphCall {
                    from: 0,
                    to: 0,
                    certain: true,
                }],
                links: vec![GraphLink {
                    path: "a.ts".into(),
                    function: None,
                    name: None,
                    direction: GraphDirection::Out,
                    certain: false,
                }],
            },
        )
        .ints(&[&["functions", "0", "line"], &["calls", "0", "from"]])
        .absent(&[&["links", "0", "function"], &["links", "0", "name"]]),
        reply(
            "graph_overview",
            "graph.overview",
            &GraphOverviewResult {
                state: GraphState::Ready,
                done: 2,
                total: 2,
                files: vec![GraphFileNode {
                    path: "a.ts".into(),
                    symbols: 1,
                }],
                links: vec![(0, 1)],
            },
        )
        .ints(&[&["done"], &["files", "0", "symbols"], &["links", "0", "0"]]),
        reply(
            "graph_search",
            "graph.search",
            &vec![GraphHit {
                path: "a.ts".into(),
                function: None,
                line: None,
            }],
        )
        .absent(&[&["0", "function"], &["0", "line"]]),
        reply(
            "monitor_list",
            "monitor.list",
            &MonitorListResult {
                items: vec![
                    MonitorItem {
                        key: "load".into(),
                        title: "부하".into(),
                        body: MonitorBody::Line {
                            series: vec![MonitorSeries {
                                label: "cpu".into(),
                                points: vec![(0.0, 1.5), (1.0, 2.5)],
                                color: Some("#4fc1ff".into()),
                            }],
                            x_label: None,
                            y_label: Some("%".into()),
                        },
                        updated_at: "2026-12-16T00:00:00.000Z".into(),
                        watch: Some(MonitorWatch {
                            cmd: "uptime-json".into(),
                            every: 2,
                        }),
                        error: None,
                    },
                    MonitorItem {
                        key: "dl".into(),
                        title: "받기".into(),
                        body: MonitorBody::Progress {
                            value: 3.0,
                            max: 10.0,
                            label: None,
                            color: None,
                        },
                        updated_at: "2026-12-16T00:00:00.000Z".into(),
                        watch: None,
                        error: None,
                    },
                ],
            },
        )
        .absent(&[
            &["items", "0", "xLabel"],
            &["items", "0", "error"],
            &["items", "1", "label"],
            &["items", "1", "color"],
            &["items", "1", "watch"],
        ]),
        request(
            "memory_delete_params",
            "memory.delete",
            &MemoryDeleteParams {
                scope: MemoryScope::Global,
                name: "old-note".into(),
                workspace_id: None,
            },
        )
        .absent(&[&["workspaceId"]]),
        reply(
            "install_harnesses",
            "install.harnesses",
            &InstallHarnessesResult {
                harnesses: vec![
                    HarnessInstallInfo {
                        harness: Harness::Claude,
                        path: Some("/usr/local/bin/claude".into()),
                        version: Some("2.1.0 (Claude Code)".into()),
                        logged_in: true,
                    },
                    HarnessInstallInfo {
                        harness: Harness::Codex,
                        path: Some("/usr/local/bin/codex".into()),
                        version: None,
                        logged_in: false,
                    },
                    HarnessInstallInfo {
                        harness: Harness::Agy,
                        path: None,
                        version: None,
                        logged_in: false,
                    },
                ],
            },
        )
        .absent(&[
            &["harnesses", "1", "version"],
            &["harnesses", "2", "path"],
            &["harnesses", "2", "version"],
        ]),
        reply(
            "search_query",
            "search.query",
            &SearchQueryResult {
                sessions: vec![SearchSessionHit {
                    workspace_id: "app-1a2b".into(),
                    session_id: "s1".into(),
                    title: "배포 작업".into(),
                    workspace_title: "알파".into(),
                    updated_at: "2026-12-16T00:00:00.000Z".into(),
                }],
                conversations: vec![SearchConversationHit {
                    source: ConversationSource::Ir,
                    workspace_id: "app-1a2b".into(),
                    session_id: None,
                    turn_id: None,
                    snapshot_name: None,
                    title: "알파".into(),
                    excerpt: "배포 목표".into(),
                    updated_at: "2026-12-16T00:30:00.000Z".into(),
                }],
            },
        )
        .absent(&[
            &["conversations", "0", "sessionId"],
            &["conversations", "0", "turnId"],
            &["conversations", "0", "snapshotName"],
        ]),
        request(
            "hook_event_params",
            "hook.event",
            &HookEventParams {
                agent: Harness::Codex,
                event: "Stop".into(),
                stdin: "{}".into(),
                env: HookEnv {
                    codex_thread_id: Some("t1".into()),
                    antigravity_conversation_id: None,
                    claude_code_entrypoint: None,
                },
            },
        )
        .absent(&[&["env", "ANTIGRAVITY_CONVERSATION_ID"]]),
        reply(
            "hook_output_claude_start",
            "hook.event",
            &HookOutput::empty_for(Harness::Claude, "UserPromptSubmit"),
        )
        .absent(&[&["decision"]]),
        reply(
            "usage_get",
            "usage.get",
            &UsageResult {
                snapshots: vec![UsageSnapshot {
                    cli: Harness::Claude,
                    plan_name: None,
                    windows: vec![UsageWindow {
                        id: UsageWindowId::Session,
                        used_percent: 12.5,
                        resets_at: None,
                    }],
                    groups: None,
                    fetched_at: 1_765_843_200_000,
                    status: UsageStatus::Ok,
                }],
            },
        )
        .ints(&[&["snapshots", "0", "fetchedAt"]])
        .absent(&[&["snapshots", "0", "groups"]])
        .nulls(&[
            &["snapshots", "0", "planName"],
            &["snapshots", "0", "windows", "0", "resetsAt"],
        ]),
    ]
}

fn render(s: &Sample) -> String {
    let file = json!({
        "kind": s.kind,
        "type": s.ts_type,
        "line": s.line,
        "integers": s.integers,
        "absent": s.absent,
        "nulls": s.nulls,
    });
    let mut body = serde_json::to_string_pretty(&file).unwrap();
    body.push('\n');
    body
}

fn read_dir_json(dir: &Path) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.ends_with(".json") {
                out.insert(name, std::fs::read_to_string(e.path()).unwrap());
            }
        }
    }
    out
}

// 잡는 결함: 송신 경로나 메시지 타입이 바뀌었는데 저장소 견본(=TS 쪽 계약 검사 대상)이 옛 모양으로 남는다.
#[test]
fn serialization_samples() {
    let fresh: BTreeMap<String, String> = samples()
        .iter()
        .map(|s| (format!("{}.json", s.name), render(s)))
        .collect();
    let write_to = |dir: &Path| {
        std::fs::create_dir_all(dir).unwrap();
        for old in read_dir_json(dir).keys() {
            std::fs::remove_file(dir.join(old)).unwrap();
        }
        for (name, body) in &fresh {
            std::fs::write(dir.join(name), body).unwrap();
        }
    };
    if let Some(out) = std::env::var_os("ERGANE_SAMPLES_OUT") {
        write_to(Path::new(&out));
        return;
    }
    let repo_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/protocol_samples");
    if std::env::var_os("ERGANE_UPDATE_PROTOCOL").is_some() {
        write_to(&repo_dir);
        return;
    }
    let committed = read_dir_json(&repo_dir);
    let differ: Vec<&String> = fresh
        .keys()
        .chain(committed.keys())
        .filter(|k| fresh.get(*k) != committed.get(*k))
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect();
    assert!(
        differ.is_empty(),
        "tests/protocol_samples가 송신 결과와 다르다: {differ:?}. ERGANE_UPDATE_PROTOCOL=1 cargo test -p ergane-core --test protocol 로 다시 만든다"
    );
}
