//! 가짜 claude · codex · agy.
//!
//! - `AB_FAKE_ARGS`: 받은 인자를 한 줄에 하나씩 적을 파일(필수)
//! - `AB_FAKE_STAY`: 있으면 한 턴 뒤 끝나지 않고 표준 입력이 닫힐 때까지 머문다(PTY로 띄울 때)

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};

use ergane_platform::ipc::{self, Endpoint};
use serde_json::{Value, json};

fn home() -> PathBuf {
    ergane_platform::env::home().expect("홈")
}

fn dir_from(var: &str, default: &str) -> PathBuf {
    std::env::var_os(var).map_or_else(|| home().join(default), PathBuf::from)
}

fn after<'a>(args: &'a [String], option: &str) -> Option<&'a str> {
    let at = args.iter().position(|a| a == option)?;
    args.get(at + 1).map(String::as_str)
}

fn add(path: &Path, line: Value) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    super::append(path.to_str().unwrap(), &line.to_string());
}

/// 실행 파일의 `hook` 하위 명령과 같은 요청을 core에 보낸다.
fn hook(agent: &str, event: &str, stdin: Value) {
    let ws = PathBuf::from(std::env::var_os("ERGANE_WS_DIR").unwrap());
    let root = ws.ancestors().nth(2).unwrap();
    let endpoint = Endpoint::find(&root.join("core.sock"), &root.join("core.json")).unwrap();
    let mut core = ipc::connect_blocking(&endpoint).unwrap();
    let session =
        json!({ "workspaceDir": ws, "sessionId": std::env::var("ERGANE_WS_SESSION").unwrap() });
    let env: serde_json::Map<String, Value> = ["CODEX_THREAD_ID", "ANTIGRAVITY_CONVERSATION_ID"]
        .into_iter()
        .filter_map(|k| Some((k.to_owned(), std::env::var(k).ok()?.into())))
        .collect();
    let calls = [
        json!({ "jsonrpc": "2.0", "id": 1, "method": "hello", "params": { "client": "hook", "version": "fake", "protocol": 1, "session": session } }),
        json!({ "jsonrpc": "2.0", "id": 2, "method": "hook.event", "params": { "agent": agent, "event": event, "stdin": stdin.to_string(), "env": env } }),
    ];
    for call in calls {
        core.write_all(format!("{call}\n").as_bytes()).unwrap();
    }
    for line in BufReader::new(core).lines() {
        if serde_json::from_str::<Value>(&line.unwrap()).unwrap()["id"] == 2 {
            return;
        }
    }
}

/// 한 턴: 시작 훅 → transcript → 끝 훅.
pub fn turn(harness: &str, args: &[String]) {
    let log = std::env::var("AB_FAKE_ARGS").expect("AB_FAKE_ARGS가 없다");
    std::fs::write(log, args.join("\n") + "\n").unwrap();
    let pid = std::process::id();
    match harness {
        "claude" => {
            let id = after(args, "--session-id").or_else(|| after(args, "--resume"));
            let id = id.expect("세션 id");
            let at =
                dir_from("CLAUDE_CONFIG_DIR", ".claude").join(format!("projects/-fake/{id}.jsonl"));
            hook(
                "claude",
                "UserPromptSubmit",
                json!({ "session_id": id, "prompt": "hi" }),
            );
            add(
                &at,
                json!({ "type": "user", "promptSource": "typed", "uuid": format!("u-{pid}"), "timestamp": "2026-12-16T00:00:00.000Z", "message": { "role": "user", "content": "hi" } }),
            );
            add(
                &at,
                json!({ "type": "assistant", "timestamp": "2026-12-16T00:00:01.000Z", "message": { "role": "assistant", "stop_reason": "end_turn", "content": [{ "type": "text", "text": "hello" }] } }),
            );
            hook(
                "claude",
                "Stop",
                json!({ "session_id": id, "transcript_path": at }),
            );
        }
        "codex" => {
            let id =
                after(args, "resume").map_or_else(|| format!("fake-codex-{pid}"), str::to_owned);
            let at = dir_from("CODEX_HOME", ".codex").join(format!(
                "sessions/2026/12/16/rollout-2026-12-16T00-00-00-{id}.jsonl"
            ));
            hook(
                "codex",
                "UserPromptSubmit",
                json!({ "session_id": id, "prompt": "hi" }),
            );
            let said = |role: &str, kind: &str, text: &str| json!({ "type": "message", "role": role, "content": [{ "type": kind, "text": text }] });
            add(
                &at,
                json!({ "type": "response_item", "timestamp": "2026-12-16T00:00:00.000Z", "payload": said("user", "input_text", "hi") }),
            );
            add(
                &at,
                json!({ "type": "response_item", "timestamp": "2026-12-16T00:00:01.000Z", "payload": said("assistant", "output_text", "hello") }),
            );
            add(
                &at,
                json!({ "type": "event_msg", "timestamp": "2026-12-16T00:00:02.000Z", "payload": { "type": "task_complete" } }),
            );
            hook(
                "codex",
                "Stop",
                json!({ "session_id": id, "transcript_path": at }),
            );
        }
        "agy" => {
            let id = after(args, "--conversation")
                .map_or_else(|| format!("fake-agy-{pid}"), str::to_owned);
            let base = home().join(".gemini/antigravity-cli");
            std::fs::create_dir_all(base.join("conversations")).unwrap();
            std::fs::write(base.join(format!("conversations/{id}.db")), "db").unwrap();
            let at = base.join(format!(
                "brain/{id}/.system_generated/logs/transcript_full.jsonl"
            ));
            let n = std::fs::read_to_string(&at).map_or(0, |t| t.lines().count());
            hook("agy", "PreInvocation", json!({ "conversationId": id }));
            add(
                &at,
                json!({ "step_index": n, "type": "USER_INPUT", "source": "USER_EXPLICIT", "content": "hi" }),
            );
            add(
                &at,
                json!({ "step_index": n + 1, "type": "PLANNER_RESPONSE", "source": "MODEL", "content": "hello" }),
            );
            hook(
                "agy",
                "Stop",
                json!({ "conversationId": id, "transcriptPath": at, "fullyIdle": true }),
            );
        }
        _ => panic!("모르는 하니스: {harness}"),
    }
    if std::env::var_os("AB_FAKE_STAY").is_some() {
        super::stdin_text();
    }
}

/// 홈의 `fake-delete`에 적힌 줄(`sleep=<초>`, `fail=1`, `noise=1`)대로 늦거나 실패한다.
fn obey(who: &str) {
    let orders = std::fs::read_to_string(home().join("fake-delete")).unwrap_or_default();
    for order in orders.lines() {
        match order.split_once('=') {
            Some(("sleep", s)) => {
                std::thread::sleep(std::time::Duration::from_secs_f64(s.parse().unwrap()));
            }
            Some(("noise", _)) => super::fill(std::io::stderr(), "300000"),
            _ => {}
        }
    }
    if orders.lines().any(|o| o == "fail=1") {
        eprintln!("{who}: 지우지 못했다");
        std::process::exit(1);
    }
}

/// `delete --force <id>`
pub fn delete_codex(args: &[String]) {
    if args[0] != "delete" {
        std::process::exit(64);
    }
    obey("codex");
    let mut dirs = vec![home().join(".codex/sessions")];
    while let Some(dir) = dirs.pop() {
        for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let name = entry.file_name().into_string().unwrap();
            if entry.path().is_dir() {
                dirs.push(entry.path());
            } else if name.starts_with("rollout-") && name.ends_with(&format!("-{}.jsonl", args[2]))
            {
                std::fs::remove_file(entry.path()).unwrap();
            }
        }
    }
    println!("Deleted session {}.", args[2]);
}

/// `conversations clean -y <id>`. 실제 agy 1.5.31처럼 대화 파일(.db · 옛 형식 .pb)이 없으면 not found로 실패하고, 있으면 둘 다와
/// presence를 지운다(research/01 '하니스 삭제 명령 실측').
pub fn delete_agy(args: &[String]) {
    if args[..2] != ["conversations", "clean"] {
        std::process::exit(64);
    }
    obey("agy");
    let base = home().join(".gemini/antigravity-cli");
    let id = &args[3];
    let chats = ["db", "pb"].map(|ext| base.join(format!("conversations/{id}.{ext}")));
    if !chats.iter().any(|f| f.exists()) {
        eprintln!("Error: conversation \"{id}\" not found");
        std::process::exit(1);
    }
    for file in chats
        .into_iter()
        .chain([base.join(format!("presence/{id}.lock"))])
    {
        let _ = std::fs::remove_file(file);
    }
    println!("Deleted 1 conversation(s)");
}
