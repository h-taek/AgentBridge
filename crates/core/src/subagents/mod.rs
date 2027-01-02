//! 서브 띄우기 순서, 이름 발급, 정리·라운드 정리·고아 worktree 청소, 읽음 표시, `agent …`·`session new` 명령,
//! `SubagentOps` 구현(spec/03 3.7절, spec/02 2.4·4.7~4.14절).
//!
//! 주인: B4-1.
//!
//! 서브 명령은 부르는 세션의 자식만 다룬다. 서브인지는 세션 기록의 `parentSessionId`로 가른다(작업 폴더로 가르지 않는다).
//!
//! 줄과 잠금:
//! - 띄우기(`agent start`)와 고아 청소는 워크스페이스마다 한 번에 하나씩 돈다(`trees_lock`). 이름 발급 → worktree → 기록·
//!   기동이 이 잠금 안이라, 두 메인이 동시에 띄워도 같은 이름이 두 번 나가지 않고 막 만든 worktree가 청소에 걸리지 않는다.
//!   멈춘 서브를 다시 여는 것(`agent send`)도 이 잠금 안이다. 이 잠금을 쥔 채 세션 줄(새 세션, 다시 여는 서브)·워크스페이스 줄을 잡는다. 반대로 쓰기 줄을 쥔 채 이 잠금을 잡지 않는다.
//! - 정리 하나는 그 서브의 세션 줄 안에서 한다(PTY 끝내기는 `close_in_lane`, 기록은 워크스페이스 줄).

pub mod args;
pub mod cleanup;
pub mod names;
pub(crate) mod report;

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;

use crate::contracts::{NewSession, Reopened, SubagentOps};
use crate::core::{Core, NewNotice, NoticeTarget};
use crate::error::CoreError;
use crate::fsutil::now_iso;
use crate::git;
use crate::harness::Harness;
use crate::protocol::{CliRunResult, Event, NoticeKind, SessionRef, Text};
use crate::registry::{BoxFuture, CliCtx, Registry};
use crate::sessions::list::{iso_ms, now_ms, read_at};
use crate::types::{AgentRole, Seat, SessionActivity, SessionKind, SessionMeta};
use crate::workspace_store::{self, SessionPatch};
use args::Shape;

/// `agent check --wait`의 기본 상한(초).
pub const DEFAULT_WAIT_SECS: u64 = 60;
/// 인자가 없는 명령.
const NO_ARGS: Shape = Shape {
    positional: 0,
    flags: &[],
    values: &[],
};
/// 서브 이름 하나만 받는 명령.
const ONE_NAME: Shape = Shape {
    positional: 1,
    flags: &[],
    values: &[],
};
const WAIT_POLL: Duration = Duration::from_secs(1);

/// 서브 세션이 `agent start`·`session new`를 부르면(spec/02 4.7절).
pub const NESTED_REFUSAL: &str = "서브 세션에서는 새 세션을 띄우지 않는다. 다른 에이전트가 필요한 일은 보고에 적어 메인에게 넘긴다.";
/// 오케스트레이터가 `agent start --orchestrator`를 부르면(spec/02 4.9절).
const ORCHESTRATOR_REFUSAL: &str = "오케스트레이터는 메인 세션만 띄운다.";
/// 띄운 서브의 첫 턴이 시작될 때까지, 끝난 서브의 보고가 오케스트레이터에 닿을 때까지 기다리는 시간(spec/02 4.10절).
const HANDOFF_GRACE_MS: u64 = 60_000;

// ─── 공용 ───

/// CLI 결과: 성공은 글 + 개행, 실패는 `ergane: <문구>`와 종료 코드 2.
fn done(r: Result<String, CoreError>) -> CliRunResult {
    match r {
        Ok(s) => CliRunResult::ok(format!("{s}\n")),
        Err(e) => CliRunResult::err(format!("ergane: {}\n", e.message), 2),
    }
}

/// 부르는 세션.
struct Caller {
    core: Core,
    ws: String,
    sid: String,
}

fn caller(c: &CliCtx) -> Result<Caller, CoreError> {
    let sid = c
        .session
        .session_id
        .clone()
        .ok_or_else(|| CoreError::invalid("이 세션의 신원을 알 수 없다"))?;
    Ok(Caller {
        core: c.core.clone(),
        ws: c.session.workspace_id.clone(),
        sid,
    })
}

fn workspace_path(core: &Core, ws: &str) -> Result<PathBuf, CoreError> {
    workspace_store::read_workspace(core.paths(), ws)?
        .workspace_path()
        .map(PathBuf::from)
        .ok_or_else(|| CoreError::failed("이 프로젝트의 폴더 경로를 알 수 없다"))
}

/// 서브 이름이 경로 조각으로 쓰일 수 있는가(발급한 이름은 늘 통과한다).
fn check_name(name: &str) -> Result<(), CoreError> {
    if crate::cli_dispatch::valid_session_id(name) {
        Ok(())
    } else {
        Err(CoreError::invalid(format!("서브 이름이 틀렸다: {name:?}")))
    }
}

/// 부르는 세션의 자리. 기록을 못 찾으면 메인으로 본다.
fn seat(sessions: &[SessionMeta], sid: &str) -> Seat {
    sessions
        .iter()
        .find(|s| s.session_id == sid)
        .map_or(Seat::Main, |s| {
            Seat::of(s.parent_session_id.as_deref(), s.agent_role)
        })
}

/// 기준 폴더(spec/02 4.9절): 부르는 세션의 작업 폴더. 격리 서브(오케스트레이터)면 그 worktree, 아니면 원본 폴더다.
/// worktree가 사라졌으면 원본으로 넘어가지 않고 멈춘다.
fn base_dir(core: &Core, ws: &str, sid: &str) -> Result<PathBuf, CoreError> {
    let root = workspace_path(core, ws)?;
    let sessions = workspace_store::list_sessions(core.paths(), ws)?;
    let Some(me) = sessions
        .iter()
        .find(|s| s.session_id == sid && s.isolated == Some(true))
    else {
        return Ok(root);
    };
    let tree = core
        .paths()
        .tree_dir(ws, me.agent_name.as_deref().unwrap_or_default());
    if tree.is_dir() {
        Ok(tree)
    } else {
        Err(CoreError::failed(format!(
            "이 세션의 작업 폴더가 없다 ({})",
            ergane_platform::path::stored(&tree)
        )))
    }
}

fn is_live(core: &Core, sid: &str) -> bool {
    crate::sessions::hub_of(core)
        .and_then(|h| h.get(sid))
        .is_some_and(|l| !l.is_ended())
}

/// 워크스페이스마다 띄우기·고아 청소를 하나씩 세우는 잠금.
fn trees_lock(core: &Core, ws: &str) -> Arc<tokio::sync::Mutex<()>> {
    static LOCKS: LazyLock<Mutex<HashMap<PathBuf, Arc<tokio::sync::Mutex<()>>>>> =
        LazyLock::new(Mutex::default);
    LOCKS
        .lock()
        .expect("trees locks")
        .entry(core.paths().trees_dir(ws))
        .or_default()
        .clone()
}

// ─── 서브 목록 ───

/// 서브 한 줄(정리 안 된 자식).
#[derive(Debug, Clone)]
struct SubRow {
    name: String,
    sid: String,
    harness: String,
    sub_model: Option<String>,
    sub_effort: Option<String>,
    title: String,
    running: bool,
    /// 격리해서 띄웠다.
    isolated: bool,
    activity: SessionActivity,
    /// 턴을 끝내고 자기 서브를 기다리는 오케스트레이터.
    waiting: bool,
    unread: bool,
    /// 마지막 턴이 실패 종료로 끝났으면 하니스가 준 오류 항목(한 줄 JSON).
    failure: Option<String>,
}

fn list_subs(core: &Core, ws: &str, caller: &str) -> Result<Vec<SubRow>, CoreError> {
    let p = core.paths();
    let hub = crate::sessions::hub_of(core);
    let all = workspace_store::list_sessions(p, ws)?;
    Ok(all
        .iter()
        .filter(|s| {
            s.parent_session_id.as_deref() == Some(caller)
                && s.agent_name.is_some()
                && s.cleaned_at.is_none()
        })
        .map(|s| {
            let live = hub
                .as_ref()
                .and_then(|h| h.get(&s.session_id))
                .filter(|l| !l.is_ended());
            let activity = match (&hub, &live) {
                (Some(h), Some(l)) => h.activity_of(core, l),
                _ => SessionActivity::Idle,
            };
            let harness = s.model.map_or("shell", Harness::as_str).to_owned();
            let failure = last_turn_failure(core, ws, &s.session_id);
            let turn_open = last_turn_signal(core, ws, &s.session_id).is_none();
            // 실패가 아닌 오케스트레이터는 자기 서브의 일이 끝날 때까지 끝난 것으로 보이지 않는다.
            let held = s.agent_role == Some(AgentRole::Orchestrator)
                && live.is_some()
                && failure.is_none();
            let waiting = held && !turn_open && awaits_subs(core, ws, &all, &s.session_id);
            SubRow {
                name: s.agent_name.clone().unwrap_or_default(),
                unread: report::is_unread(
                    &p.turn_signal_json(ws, &s.session_id),
                    &p.report_read_json(ws, &s.session_id),
                ) && !waiting
                    && !(held && turn_open),
                title: s.title.clone().unwrap_or_else(|| harness.clone()),
                harness,
                sub_model: s.sub_model.clone(),
                sub_effort: s.sub_effort.clone(),
                running: live.is_some(),
                isolated: s.isolated == Some(true),
                activity,
                waiting,
                failure,
                sid: s.session_id.clone(),
            }
        })
        .collect())
}

/// 턴을 끝낸 오케스트레이터에 기다릴 서브가 있는가: 도는 서브나 막 띄워 첫 턴이 시작되지 않은 서브가 있거나, 방금 끝난
/// 서브의 보고를 아직 받지 못했다.
fn awaits_subs(core: &Core, ws: &str, all: &[SessionMeta], sid: &str) -> bool {
    let hub = crate::sessions::hub_of(core);
    let p = core.paths();
    let ended = read_at(&p.turn_signal_json(ws, sid)).unwrap_or(0);
    all.iter()
        .filter(|s| s.parent_session_id.as_deref() == Some(sid) && s.cleaned_at.is_none())
        .any(|s| {
            let live = hub
                .as_ref()
                .and_then(|h| Some((h, h.get(&s.session_id)?)))
                .filter(|(_, l)| !l.is_ended());
            if let Some((h, l)) = live {
                // 시작 표시는 세션을 띄울 때 지워진다. 없으면 띄운 뒤 아직 턴이 없다.
                let opened = [Some(&s.created_at), s.last_chatted_at.as_ref()]
                    .into_iter()
                    .flatten()
                    .filter_map(|t| iso_ms(t))
                    .max()
                    .unwrap_or(0);
                let starting = read_at(&p.turn_start_json(ws, &s.session_id)).is_none()
                    && now_ms().saturating_sub(opened) < HANDOFF_GRACE_MS;
                if starting || h.activity_of(core, &l) == SessionActivity::Running {
                    return true;
                }
            }
            let signal = p.turn_signal_json(ws, &s.session_id);
            let at = read_at(&signal).unwrap_or(0);
            at > ended
                && now_ms().saturating_sub(at) < HANDOFF_GRACE_MS
                && report::is_unread(&signal, &p.report_read_json(ws, &s.session_id))
        })
}

fn find<'a>(subs: &'a [SubRow], name: &str) -> Result<&'a SubRow, CoreError> {
    subs.iter().find(|s| s.name == name).ok_or_else(|| {
        let known = subs.iter().map(|s| s.name.as_str()).collect::<Vec<_>>();
        CoreError::invalid(format!(
            "그런 서브가 없다: {name}. 지금 있는 것: {}",
            if known.is_empty() {
                "(없음)".to_owned()
            } else {
                known.join(", ")
            }
        ))
    })
}

/// 상태 문구(spec/02 4.10절 표).
fn state_text(s: &SubRow) -> &'static str {
    if !s.running {
        return "끝남";
    }
    if s.failure.is_some() {
        return "턴 실패";
    }
    if s.waiting {
        return "서브를 기다리는 중";
    }
    match s.activity {
        SessionActivity::Running => "도는 중",
        SessionActivity::Unknown => {
            "모름 — 출력이 멈춘 지 오래다. 끊겼을 수 있으니 열어 보거나 지침을 다시 보낸다"
        }
        SessionActivity::Done => "턴 끝남",
        SessionActivity::Failed => "턴 실패",
        SessionActivity::Idle => "노는 중",
    }
}

/// `(<하니스>[, <모델>[, <effort>]][, <상태>])`.
fn label(harness: &str, model: Option<&str>, effort: Option<&str>, state: Option<&str>) -> String {
    let mut parts = vec![harness];
    if let Some(m) = model {
        parts.push(m);
        if let Some(e) = effort {
            parts.push(e);
        }
    }
    if let Some(s) = state {
        parts.push(s);
    }
    format!("({})", parts.join(", "))
}

fn row_label(s: &SubRow, state: Option<&str>) -> String {
    label(
        &s.harness,
        s.sub_model.as_deref(),
        s.sub_effort.as_deref(),
        state,
    )
}

/// 지금 화면(spec/02 4.11절).
fn screen_section(session_dir: &Path) -> Result<String, CoreError> {
    Ok(match crate::screen::render_replay(session_dir)? {
        Some(s) if !s.text.is_empty() => {
            format!("### 지금 화면 ({}×{})\n\n{}", s.cols, s.rows, s.text)
        }
        _ => "화면 기록이 없다".to_owned(),
    })
}

// ─── list · check · read · diff ───

async fn agent_list(c: CliCtx, args: Vec<String>) -> Result<String, CoreError> {
    args::parse(&args, &NO_ARGS)?;
    let me = caller(&c)?;
    let subs = list_subs(&me.core, &me.ws, &me.sid)?;
    if subs.is_empty() {
        return Ok("띄운 서브가 없다.".to_owned());
    }
    let mut out = vec![format!("## 서브 {}개", subs.len()), String::new()];
    for s in &subs {
        out.push(format!(
            "  {}  {}  {}{}",
            s.name,
            row_label(s, Some(state_text(s))),
            s.title,
            if s.unread {
                "  · 안 읽은 보고 있음"
            } else {
                ""
            }
        ));
    }
    Ok(out.join("\n"))
}

fn woke(done: &[&SubRow], failed: &[&SubRow], stuck: &[&SubRow]) -> String {
    let mut out: Vec<String> = vec![];
    if !done.is_empty() {
        out.push(format!("## 끝난 서브 {}개", done.len()));
        out.push(String::new());
        out.extend(
            done.iter()
                .map(|s| format!("  {}  {}  {}", s.name, row_label(s, None), s.title)),
        );
        out.push(String::new());
        out.push("`agent read <이름>`으로 보고를 읽는다.".to_owned());
    }
    if !failed.is_empty() {
        if !out.is_empty() {
            out.push(String::new());
        }
        out.push(format!("## 실패로 끝난 서브 {}개", failed.len()));
        out.push(String::new());
        for s in failed {
            out.push(format!("  {}  {}  {}", s.name, row_label(s, None), s.title));
            out.push(format!(
                "    오류: {}",
                s.failure.as_deref().unwrap_or("{}")
            ));
        }
        out.push(String::new());
        out.push("하니스가 턴을 오류로 끝냈다. 오류는 하니스가 준 그대로다.".to_owned());
        out.push(
            "`agent read <이름> --screen`으로 화면을 보고, 이어서 시킬 것이 있으면 `agent send`,"
                .to_owned(),
        );
        out.push("아니면 `agent close`로 정리한다.".to_owned());
    }
    if !stuck.is_empty() {
        if !out.is_empty() {
            out.push(String::new());
        }
        out.push(format!("## 상태를 알 수 없는 서브 {}개", stuck.len()));
        out.push(String::new());
        out.extend(
            stuck
                .iter()
                .map(|s| format!("  {}  {}  {}", s.name, row_label(s, None), s.title)),
        );
        out.push(String::new());
        out.push(
            "완료 신호 없이 출력이 멈춘 지 오래다. 사용자가 턴을 끊었거나 서브가 막혀 있을 수 있다."
                .to_owned(),
        );
        out.push(
            "`agent read <이름>`으로 어디까지 갔는지 보고, 이어서 시킬 것이 있으면 `agent send`,"
                .to_owned(),
        );
        out.push("아니면 `agent close`로 정리한다.".to_owned());
    }
    out.join("\n")
}

/// 마지막 턴을 닫은 종료 신호(시작 표시 뒤에 온 것).
fn last_turn_signal(core: &Core, ws: &str, sid: &str) -> Option<report::Signal> {
    let p = core.paths();
    let start = read_at(&p.turn_start_json(ws, sid));
    report::read_signal(&p.turn_signal_json(ws, sid)).filter(|s| start.is_none_or(|t| s.at >= t))
}

/// 마지막 턴이 완료 신호로 닫혔는가.
fn last_turn_completed(core: &Core, ws: &str, sid: &str) -> bool {
    last_turn_signal(core, ws, sid).is_some_and(|s| s.complete)
}

/// 마지막 턴이 실패 종료로 닫혔으면 그 오류 항목.
fn last_turn_failure(core: &Core, ws: &str, sid: &str) -> Option<String> {
    last_turn_signal(core, ws, sid).and_then(|s| s.failure)
}

fn empty_check(core: &Core, ws: &str, subs: &[SubRow], waited: bool) -> Result<String, CoreError> {
    if subs.is_empty() {
        return Ok("띄운 서브가 없다.".to_owned());
    }
    let mut out = vec![
        if waited {
            "기다리는 동안 끝난 서브가 없다."
        } else {
            "끝났는데 안 읽은 서브가 없다."
        }
        .to_owned(),
        String::new(),
    ];
    for s in subs {
        out.push(format!(
            "  {}  {}",
            s.name,
            row_label(s, Some(state_text(s)))
        ));
        if !s.running && !last_turn_completed(core, ws, &s.sid) {
            out.push("    — 완료 신호 없이 끝났다.".to_owned());
            out.push(String::new());
            out.push(screen_section(&core.paths().session_dir(ws, &s.sid))?);
            out.push(String::new());
        }
    }
    Ok(out.join("\n").trim_end().to_owned())
}

/// 깨운 결과에 실패로 끝난 서브가 있을 때의 종료 코드(spec/02 4.10절).
const FAILED_EXIT: i32 = 3;

async fn agent_check(c: CliCtx, args: Vec<String>) -> Result<(String, i32), CoreError> {
    let me = caller(&c)?;
    let a = args::parse(
        &args,
        &Shape {
            positional: 0,
            flags: &["--wait"],
            values: &["--for"],
        },
    )?;
    let wait = a.has("--wait");
    let for_secs = a.int_opt("--for")?.unwrap_or(DEFAULT_WAIT_SECS);
    let deadline = tokio::time::Instant::now() + Duration::from_secs(for_secs);
    let mut first = true;
    let mut closing = false;
    loop {
        if !first {
            tokio::select! {
                () = tokio::time::sleep(WAIT_POLL) => {}
                // 내려가는 core는 더 기다리지 않고 지금 결과로 답한다.
                () = me.core.closing() => closing = true,
            }
        }
        let subs = list_subs(&me.core, &me.ws, &me.sid)?;
        let done: Vec<&SubRow> = subs
            .iter()
            .filter(|s| s.unread && s.failure.is_none())
            .collect();
        let failed: Vec<&SubRow> = subs
            .iter()
            .filter(|s| s.unread && s.failure.is_some())
            .collect();
        let stuck: Vec<&SubRow> = subs
            .iter()
            .filter(|s| !s.unread && s.activity == SessionActivity::Unknown)
            .collect();
        if !done.is_empty() || !failed.is_empty() || !stuck.is_empty() {
            let code = if failed.is_empty() { 0 } else { FAILED_EXIT };
            return Ok((woke(&done, &failed, &stuck), code));
        }
        if !wait || closing || tokio::time::Instant::now() >= deadline {
            return Ok((empty_check(&me.core, &me.ws, &subs, wait)?, 0));
        }
        first = false;
    }
}

async fn agent_read(c: CliCtx, args: Vec<String>) -> Result<String, CoreError> {
    let me = caller(&c)?;
    let a = args::parse(
        &args,
        &Shape {
            positional: 1,
            flags: &["--screen"],
            values: &["--last"],
        },
    )?;
    let name = a.name("read")?;
    let screen = a.has("--screen");
    if screen && a.opt("--last").is_some() {
        return Err(CoreError::invalid("--screen은 --last와 함께 쓰지 않는다"));
    }
    let last = a.int_opt("--last")?;
    let subs = list_subs(&me.core, &me.ws, &me.sid)?;
    let sub = find(&subs, name)?;
    let p = me.core.paths();
    let dir = p.session_dir(&me.ws, &sub.sid);
    // 읽음 표시는 이 명령만 쓴다. 출력을 다 만든 뒤에 쓴다 — 읽다 실패하면 안 읽음으로 남는다.
    let at = now_ms();
    let out = read_output(
        sub,
        name,
        &dir,
        &p.session_turns_jsonl(&me.ws, &sub.sid),
        screen,
        last,
    )?;
    report::mark_read(&p.report_read_json(&me.ws, &sub.sid), at)?;
    Ok(out)
}

/// `agent read`의 출력(spec/02 4.10절).
fn read_output(
    sub: &SubRow,
    name: &str,
    dir: &Path,
    turns_file: &Path,
    screen: bool,
    last: Option<u64>,
) -> Result<String, CoreError> {
    if screen {
        return screen_section(dir);
    }
    let all = crate::turns::read_all(turns_file)?;
    let Some(last_turn) = all.last() else {
        return Ok(format!(
            "{name}: 아직 기록된 턴이 없다.{}\n\n{}",
            if sub.running {
                ""
            } else {
                " 세션은 이미 끝났다."
            },
            screen_section(dir)?
        ));
    };
    let turns = match last {
        Some(n) => &all[all.len().saturating_sub(n as usize)..],
        None => &all[..],
    };
    let mut out = vec![
        format!(
            "## {name} ({}) 의 기록 — {}턴, 오래된 것부터",
            sub.harness,
            turns.len()
        ),
        String::new(),
    ];
    for t in turns {
        out.push(format!("[{}]", t.completed_at));
        out.push(format!("user: {}", t.user));
        out.push(format!("assistant: {}", t.assistant_body));
        out.push(String::new());
    }
    // `--last`로 잘랐어도 빈 답인지는 기록 전체의 마지막 턴으로 본다.
    let empty_reply = last_turn.assistant_body.trim().is_empty();
    let active = sub.running
        && matches!(
            sub.activity,
            SessionActivity::Running | SessionActivity::Unknown
        );
    if empty_reply || active {
        out.push(screen_section(dir)?);
    }
    Ok(out.join("\n"))
}

async fn agent_diff(c: CliCtx, args: Vec<String>) -> Result<String, CoreError> {
    let me = caller(&c)?;
    let a = args::parse(
        &args,
        &Shape {
            positional: 1,
            flags: &["--stat"],
            values: &[],
        },
    )?;
    let name = a.name("diff")?;
    let subs = list_subs(&me.core, &me.ws, &me.sid)?;
    let sub = find(&subs, name)?;
    check_name(name)?;
    let repo = base_dir(&me.core, &me.ws, &me.sid)?;
    let d = git::subagent_diff(&repo, &me.core.paths().tree_dir(&me.ws, name)).await?;
    if d.snapshot.files.is_empty() {
        return Ok(format!(
            "{name}: 바뀐 파일이 없다.{}",
            if d.isolated {
                ""
            } else {
                " 네 작업 폴더에서 돌았으므로 파일을 안 고치는 일이었을 수 있다."
            }
        ));
    }
    let head = match &d.base {
        Some(base) if d.isolated => format!(
            "## {name} ({}) 의 변경 — 격리 worktree, 분기점 {} 이후 전체",
            sub.harness,
            &base[..base.len().min(8)]
        ),
        _ => format!(
            "## {name} ({}) 의 변경 — 작업 폴더의 지금 상태. 이 서브가 아니라 너와 사용자가 고친 것도 함께 들어 있다",
            sub.harness
        ),
    };
    let mut out = vec![head, String::new(), d.snapshot.stat.clone()];
    if a.has("--stat") {
        return Ok(out.join("\n"));
    }
    // 화면에 낼 글만 바꾼다(머지는 바이트 그대로 쓴다).
    let cut = git::truncate_patch(
        &String::from_utf8_lossy(&d.snapshot.patch),
        git::PATCH_LIMIT_BYTES,
    );
    out.push(String::new());
    out.push(cut.patch);
    if !cut.omitted.is_empty() {
        out.push(String::new());
        out.push(format!(
            "— 패치가 상한({}바이트)을 넘어 여기서 잘랐다. 안 실린 파일 {}개: {}",
            git::PATCH_LIMIT_BYTES,
            cut.omitted.len(),
            cut.omitted.join(", ")
        ));
    }
    Ok(out.join("\n"))
}

// ─── start · session new ───

/// 띄운 서브 하나.
struct Spawned {
    name: String,
    harness: Harness,
    model: Option<String>,
    effort: Option<String>,
}

/// 이 워크스페이스에서 쓸 이름 `count`개를 한꺼번에 발급한다(`trees_lock` 안에서 부른다).
async fn issue_names(
    core: &Core,
    ws: &str,
    repo: &Path,
    count: usize,
) -> Result<Vec<String>, CoreError> {
    let sessions = workspace_store::list_sessions(core.paths(), ws)?;
    let mut live: Vec<String> = sessions
        .iter()
        .filter(|s| s.cleaned_at.is_none())
        .filter_map(|s| s.agent_name.clone())
        .collect();
    let usage: Vec<names::NameUsage> = sessions
        .iter()
        .filter_map(|s| {
            let name = s.agent_name.clone()?;
            let at = s.last_chatted_at.as_deref().unwrap_or(&s.created_at);
            Some(names::NameUsage {
                name,
                last_used_at: iso_ms(at).unwrap_or(0),
            })
        })
        .collect();
    let folders: Vec<String> = std::fs::read_dir(core.paths().trees_dir(ws))
        .map(|rd| {
            rd.flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    // 브랜치 목록을 못 읽은 채 발급하면 이미 있는 같은 이름 브랜치와 겹친다.
    let branches = git::list_agent_branches(repo).await?;
    let mut issued = vec![];
    for _ in 0..count {
        let n = names::issue_name(
            live.iter().map(String::as_str),
            folders.iter().map(String::as_str),
            branches.iter().map(String::as_str),
            &usage,
        );
        live.push(n.clone());
        issued.push(n);
    }
    Ok(issued)
}

/// 이 호출이 만든 격리 서브의 worktree와 브랜치를 걷는다(띄우지 못한 그 서브는 없던 것이 된다). worktree를 만든 뒤에만
/// 부르고, 지우기 전에 그것이 이 저장소의 `ergane/<이름>` worktree인지 다시 확인한다.
async fn discard_tree(repo: &Path, tree: &Path, name: &str) {
    match git::owns_worktree(repo, tree, name).await {
        Ok(true) => {}
        Ok(false) => {
            tracing::warn!(
                name,
                "실패한 서브의 worktree가 이 호출이 만든 모양이 아니라 남긴다"
            );
            return;
        }
        Err(e) => {
            tracing::warn!(name, "실패한 서브의 worktree를 확인하지 못해 남긴다: {e}");
            return;
        }
    }
    if let Err(e) = git::remove_worktree(repo, tree).await {
        tracing::warn!(name, "실패한 서브의 worktree를 지우지 못했다: {e}");
        return;
    }
    if let Err(e) = git::delete_branch(repo, name).await {
        tracing::warn!(name, "실패한 서브의 브랜치를 지우지 못했다: {e}");
    }
}

/// `--effort`를 생략했을 때 띄우는 값(spec/02 4.9절).
pub const DEFAULT_EFFORT: &str = "high";

/// 모델을 준 하니스만 목록으로 검사하고(하나라도 걸리면 오류 문구들), 하니스마다 띄울 effort를 정한다(spec/02 4.9절):
/// 준 effort가 있으면 그것, 모델을 줬으면 그 모델의 effort 목록에 `high`가 있을 때 `high`(없거나 effort를 받지 않는
/// 모델이면 effort 없이), 모델을 주지 않았으면 목록을 보지 않고 `high`. 목록 조회는 `lookup`(시험이 바꿔 끼운다)으로
/// 모델을 준 하니스마다 동시에 한다.
async fn check_models<F, Fut>(
    harnesses: &[Harness],
    models: &BTreeMap<Harness, String>,
    efforts: &BTreeMap<Harness, String>,
    lookup: F,
) -> Result<BTreeMap<Harness, String>, CoreError>
where
    F: Fn(Harness) -> Fut,
    Fut: std::future::Future<Output = Result<Vec<crate::models::ListedModel>, CoreError>>
        + Send
        + 'static,
{
    let mut set = tokio::task::JoinSet::new();
    let asked: std::collections::BTreeSet<Harness> = harnesses
        .iter()
        .copied()
        .filter(|h| models.contains_key(h))
        .collect();
    for h in asked {
        let f = lookup(h);
        set.spawn(async move { (h, f.await) });
    }
    let mut listed = HashMap::new();
    while let Some(r) = set.join_next().await {
        if let Ok((h, rows)) = r {
            listed.insert(h, rows);
        }
    }
    let mut errors = vec![];
    for (h, m) in models {
        let fallback = Err(CoreError::failed("조회가 끝나지 못했다"));
        let rows = listed.get(h).unwrap_or(&fallback);
        if let Err(e) = crate::models::validate_selection(
            *h,
            Some(m),
            efforts.get(h).map(String::as_str),
            rows.as_ref().map(Vec::as_slice),
        ) {
            errors.push(e.message);
        }
    }
    if !errors.is_empty() {
        return Err(CoreError::invalid(errors.join("\n")));
    }
    let mut out = BTreeMap::new();
    for h in harnesses {
        let rows = listed.get(h).and_then(|rows| rows.as_ref().ok());
        let effort = match (efforts.get(h), models.get(h)) {
            (Some(e), _) => Some(e.clone()),
            (None, Some(m)) => rows
                .and_then(|rows| rows.iter().find(|r| &r.id == m))
                .filter(|row| row.efforts.iter().any(|e| e == DEFAULT_EFFORT))
                .map(|_| DEFAULT_EFFORT.to_owned()),
            // opencode와 hermes의 추론 강도는 모델에 딸려 있어 모델 없이는 정할 수 없다.
            (None, None) if h.uses_server() => None,
            (None, None) => Some(DEFAULT_EFFORT.to_owned()),
        };
        if let Some(e) = effort {
            out.insert(*h, e);
        }
    }
    Ok(out)
}

/// 실제 하니스에서 모델 목록을 받는다. `hermes_home`이 있으면 hermes는 그 홈의 목록이다.
fn lookup_models(
    core: &Core,
    hermes_home: Option<PathBuf>,
) -> impl Fn(Harness) -> BoxFuture<'static, Result<Vec<crate::models::ListedModel>, CoreError>> {
    let core = core.clone();
    move |h| {
        let core = core.clone();
        let home = hermes_home.clone();
        Box::pin(async move {
            match home {
                Some(home) if h == Harness::Hermes => {
                    crate::models::lookup_hermes(&core, Some(&home)).await
                }
                _ => crate::models::lookup(h, &core).await,
            }
        })
    }
}

struct StartReq {
    prompt: String,
    title: String,
    harnesses: Vec<Harness>,
    models: BTreeMap<Harness, String>,
    efforts: BTreeMap<Harness, String>,
    launch_args: Vec<String>,
    isolate: bool,
    role: Option<AgentRole>,
}

/// `--args`를 인자 목록으로. 하니스가 여럿이거나 금지 인자가 있으면 거절한다.
fn session_args(raw: Option<&str>, harnesses: &[Harness]) -> Result<Vec<String>, CoreError> {
    let (Some(raw), Some(&first)) = (raw, harnesses.first()) else {
        return Ok(vec![]);
    };
    if harnesses.iter().any(|h| *h != first) {
        return Err(CoreError::invalid(
            "--args는 하니스를 하나만 받는다. 하니스마다 따로 부른다",
        ));
    }
    crate::launch_args::parse_session_args(first, raw)
}

fn parse_start(args: &[String]) -> Result<StartReq, CoreError> {
    let a = args::parse(
        args,
        &Shape {
            positional: 0,
            flags: &["--isolate", "--orchestrator"],
            values: &[
                "--title",
                "--prompt",
                "--harness",
                "--model",
                "--effort",
                "--args",
            ],
        },
    )?;
    let prompt = a
        .opt("--prompt")
        .ok_or_else(|| CoreError::invalid("agent start에는 --prompt가 온다"))?;
    let title = a
        .opt("--title")
        .ok_or_else(|| CoreError::invalid("agent start에는 --title이 온다"))?;
    if prompt.trim().is_empty() {
        return Err(CoreError::invalid("프롬프트가 비어 있다"));
    }
    if title.trim().is_empty() {
        return Err(CoreError::invalid(
            "이름이 비어 있다. agent start에는 --title이 온다",
        ));
    }
    let harnesses = args::harnesses(a.opt("--harness"), &[Harness::Claude])?;
    let models = args::harness_pairs("--model", a.opt("--model"), &harnesses)?;
    let efforts = args::harness_pairs("--effort", a.opt("--effort"), &harnesses)?;
    args::check_effort_has_model(&models, &efforts)?;
    let launch_args = session_args(a.opt("--args"), &harnesses)?;
    Ok(StartReq {
        prompt: prompt.to_owned(),
        title: title.to_owned(),
        harnesses,
        models,
        efforts,
        launch_args,
        isolate: a.has("--isolate"),
        role: a.has("--orchestrator").then_some(AgentRole::Orchestrator),
    })
}

async fn agent_start(c: CliCtx, args: Vec<String>) -> Result<String, CoreError> {
    let me = caller(&c)?;
    let req = parse_start(&args)?;
    let core = &me.core;
    let seat = seat(
        &workspace_store::list_sessions(core.paths(), &me.ws)?,
        &me.sid,
    );
    match seat {
        Seat::Sub => return Err(CoreError::not_allowed(NESTED_REFUSAL)),
        Seat::Orchestrator if req.role.is_some() => {
            return Err(CoreError::not_allowed(ORCHESTRATOR_REFUSAL));
        }
        _ => {}
    }
    // `--args`의 `-p`는 그 프로필이 있는지 먼저 보고, 모델도 그 프로필의 목록으로 본다(spec/02 4.9절).
    let hermes_home = match req.harnesses.first() {
        Some(Harness::Hermes) => crate::adapter::hermes::args_home(core, &req.launch_args).await?,
        _ => None,
    };
    let efforts = check_models(
        &req.harnesses,
        &req.models,
        &req.efforts,
        lookup_models(core, hermes_home),
    )
    .await?;
    let repo = workspace_path(core, &me.ws)?;
    let base = base_dir(core, &me.ws, &me.sid)?;
    if req.isolate && !git::is_git_repo(&repo).await {
        return Err(CoreError::invalid(format!(
            "이 프로젝트는 git 저장소가 아니라 격리할 수 없다 ({}). --isolate 없이 띄우거나 먼저 git init 한다.",
            ergane_platform::path::stored(&repo)
        )));
    }
    // 원본 폴더만 보는 조회라 줄을 서기 전에 한다.
    let missing = match req.isolate {
        true => Some(git::list_missing_paths(&repo).await),
        false => None,
    };
    let lock = trees_lock(core, &me.ws);
    let _held = lock.lock().await;
    // 줄을 서는 사이 멈추거나 정리된 오케스트레이터 아래에 서브를 남기지 않는다.
    if seat == Seat::Orchestrator && !is_live(core, &me.sid) {
        return Err(CoreError::failed("부른 세션이 끝나 서브를 띄우지 않았다"));
    }
    let names = issue_names(core, &me.ws, &repo, req.harnesses.len()).await?;
    let viewers = core.viewer_lookup().viewers(&me.sid);
    let mut spawned = vec![];
    for (h, name) in req.harnesses.iter().copied().zip(names) {
        let mut cwd = base.clone();
        let mut prompt = req.prompt.clone();
        let tree = core.paths().tree_dir(&me.ws, &name);
        if req.isolate {
            let made = async {
                std::fs::create_dir_all(core.paths().trees_dir(&me.ws))?;
                git::add_worktree(&base, &tree, &name).await
            }
            .await;
            if let Err(e) = made {
                // 만들지 못했으면 이 호출의 것이 없다. 같은 이름으로 이미 있던 것은 건드리지 않는다.
                tracing::warn!(name, "격리 서브의 worktree를 만들지 못했다: {e}");
                continue;
            }
            crate::trust::trust_isolated_worktree(core.home(), &tree);
            match &missing {
                Some(Ok(missing)) => {
                    prompt = format!(
                        "{}\n\n{prompt}",
                        git::isolation_preamble(&repo, &tree, missing)
                    );
                }
                Some(Err(e)) => {
                    tracing::warn!(name, "누락 경로 목록을 못 읽어 안내문을 뺐다: {e}");
                }
                None => {}
            }
            cwd = tree.clone();
        }
        let r = core
            .session_lifecycle()
            .create(
                core.clone(),
                NewSession {
                    workspace_id: me.ws.clone(),
                    kind: SessionKind::Cli,
                    harness: Some(h),
                    model: req.models.get(&h).cloned(),
                    effort: efforts.get(&h).cloned(),
                    title: Some(req.title.clone()),
                    prompt: Some(prompt),
                    shell: None,
                    cwd,
                    isolated: req.isolate,
                    parent_session_id: Some(me.sid.clone()),
                    agent_name: Some(name.clone()),
                    agent_role: req.role,
                    launch_args: req.launch_args.clone(),
                    size: None,
                    open_tab_hosts: viewers.clone(),
                },
            )
            .await;
        match r {
            Ok(_) => spawned.push(Spawned {
                name,
                harness: h,
                model: req.models.get(&h).cloned(),
                effort: efforts.get(&h).cloned(),
            }),
            Err(e) => {
                tracing::warn!(name, "서브를 띄우지 못했다: {e}");
                if req.isolate {
                    discard_tree(&repo, &tree, &name).await;
                }
            }
        }
    }
    if spawned.is_empty() {
        return Err(CoreError::failed("서브를 하나도 띄우지 못했다"));
    }
    let mut out = vec![
        format!(
            "서브 {}개를 띄웠다{}.",
            spawned.len(),
            if req.isolate {
                " (각자 새 worktree에서 돈다)"
            } else {
                ""
            }
        ),
        String::new(),
    ];
    for s in &spawned {
        out.push(format!(
            "  {}  {}",
            s.name,
            label(
                s.harness.as_str(),
                s.model.as_deref(),
                s.effort.as_deref(),
                None
            )
        ));
    }
    out.push(String::new());
    out.push("보고는 `agent check`로 확인하고 `agent read <이름>`으로 읽는다.".to_owned());
    if req.isolate {
        out.push(
            "끝나면 `agent close <이름>`으로 정리한다 — 폴더와 브랜치가 함께 사라진다.".to_owned(),
        );
    }
    Ok(out.join("\n"))
}

/// 부르는 세션을 고정한다. 푸는 명령은 없다(spec/02 2.2절).
async fn session_pin(c: CliCtx, args: Vec<String>) -> Result<String, CoreError> {
    let me = caller(&c)?;
    args::parse(&args, &NO_ARGS)?;
    let changed = crate::sessions::set_pinned(&me.core, &me.ws, &me.sid, true).await?;
    let mut out = match changed {
        true => "이 세션을 고정했다.".to_owned(),
        false => "이 세션은 이미 고정돼 있다.".to_owned(),
    };
    let mut others: Vec<SessionMeta> = workspace_store::list_sessions(me.core.paths(), &me.ws)?
        .into_iter()
        .filter(|s| s.pinned_at.is_some() && s.session_id != me.sid)
        .collect();
    if !others.is_empty() {
        others.sort_by(|a, b| a.pinned_at.cmp(&b.pinned_at));
        let names: Vec<String> = others
            .into_iter()
            .map(|s| {
                let harness = s.model.map_or("shell", |h| h.display_name());
                s.title.unwrap_or_else(|| harness.to_owned())
            })
            .collect();
        out.push_str(&format!("\n고정된 다른 세션: {}", names.join(", ")));
    }
    Ok(out)
}

async fn session_new(c: CliCtx, args: Vec<String>) -> Result<String, CoreError> {
    let me = caller(&c)?;
    let a = args::parse(
        &args,
        &Shape {
            positional: 0,
            flags: &[],
            values: &["--harness", "--args"],
        },
    )?;
    let raw = a.opt("--harness");
    if raw.is_some_and(|h| h.contains(',')) {
        return Err(CoreError::invalid("session new는 하니스를 하나만 받는다"));
    }
    let core = &me.core;
    let sessions = workspace_store::list_sessions(core.paths(), &me.ws)?;
    if seat(&sessions, &me.sid) != Seat::Main {
        return Err(CoreError::not_allowed(NESTED_REFUSAL));
    }
    let own = sessions
        .iter()
        .find(|s| s.session_id == me.sid)
        .and_then(|s| s.model)
        .unwrap_or(Harness::Claude);
    let harness = args::harnesses(raw, &[own])?[0];
    let launch_args = session_args(a.opt("--args"), &[harness])?;
    let cwd = workspace_path(core, &me.ws)?;
    let lifecycle = core.session_lifecycle();
    lifecycle
        .create(
            core.clone(),
            NewSession {
                workspace_id: me.ws.clone(),
                kind: SessionKind::Cli,
                harness: Some(harness),
                model: None,
                effort: None,
                title: None,
                prompt: None,
                shell: None,
                cwd,
                isolated: false,
                parent_session_id: None,
                agent_name: None,
                agent_role: None,
                launch_args,
                size: lifecycle.size_of(&me.sid),
                open_tab_hosts: core.viewer_lookup().viewers(&me.sid),
            },
        )
        .await?;
    Ok(format!("새 메인 세션을 열었다 ({harness})."))
}

// ─── send · stop · merge ───

async fn agent_send(c: CliCtx, args: Vec<String>) -> Result<String, CoreError> {
    let me = caller(&c)?;
    let a = args::parse(
        &args,
        &Shape {
            positional: 1,
            flags: &[],
            values: &["--prompt"],
        },
    )?;
    let name = a.name("send")?;
    let prompt = a
        .opt("--prompt")
        .filter(|p| !p.is_empty())
        .ok_or_else(|| CoreError::invalid("agent send에는 --prompt가 온다"))?;
    let subs = list_subs(&me.core, &me.ws, &me.sid)?;
    let sub = find(&subs, name)?;
    if !sub.running {
        match reopen(&me, sub, prompt).await? {
            Reopened::Continued => return Ok(format!("{name}을 다시 열고 지침을 보냈다.")),
            Reopened::Fresh => {
                return Ok(format!(
                    "{name}을 다시 열고 지침을 보냈다. 하니스에 앞 대화가 없어 새 대화로 열었다."
                ));
            }
            // 줄을 서는 사이 다른 곳에서 열렸다.
            Reopened::Running => {}
        }
    }
    crate::sessions::send_prompt(&me.core, &sub.sid, prompt).await?;
    Ok(format!("{name}에 지침을 보냈다."))
}

/// 멈춘 서브를 이어 열면서 지시를 넘긴다. 돌던 폴더가 없으면 원본에서 열지 않고 거절한다.
async fn reopen(me: &Caller, sub: &SubRow, prompt: &str) -> Result<Reopened, CoreError> {
    let (core, name) = (&me.core, &sub.name);
    let lock = trees_lock(core, &me.ws);
    let _held = lock.lock().await;
    if !is_live(core, &me.sid) {
        return Err(CoreError::failed(
            "부른 세션이 끝나 서브를 다시 열지 않았다",
        ));
    }
    let folder_gone = match sub.isolated {
        true => !core.paths().tree_dir(&me.ws, name).is_dir(),
        false => base_dir(core, &me.ws, &me.sid).is_err(),
    };
    if folder_gone {
        return Err(CoreError::failed(format!(
            "{name}의 작업 폴더가 없어 다시 열 수 없다."
        )));
    }
    let viewers = core.viewer_lookup().viewers(&me.sid);
    core.session_lifecycle()
        .reopen(core.clone(), sub.sid.clone(), prompt.to_owned(), viewers)
        .await
        .map_err(|e| CoreError::new(e.kind, format!("{name}을 다시 열지 못했다 — {}", e.message)))
}

async fn agent_stop(c: CliCtx, args: Vec<String>) -> Result<String, CoreError> {
    let me = caller(&c)?;
    let name = args::parse(&args, &ONE_NAME)?.name("stop")?.to_owned();
    let name = name.as_str();
    let subs = list_subs(&me.core, &me.ws, &me.sid)?;
    let sub = find(&subs, name)?;
    stop_tree(&me.core, &me.ws, &sub.sid).await?;
    Ok(if sub.running {
        format!("{name}을 끝냈다.")
    } else {
        format!("{name}은 이미 끝나 있다.")
    })
}

/// 서브의 하니스 프로세스와 그 아래 서브의 것을 끝낸다. 자신을 먼저 끝내야 그사이 새 서브를 띄우지 않는다.
/// 받아 둔 `agent start`가 끝나기를 기다린 뒤 아래 서브를 센다.
async fn stop_tree(core: &Core, ws: &str, sid: &str) -> Result<(), CoreError> {
    stop_one(core, sid).await?;
    for child in subs_under(core, ws, sid).await? {
        stop_one(core, &child.session_id).await?;
    }
    Ok(())
}

async fn stop_one(core: &Core, sid: &str) -> Result<(), CoreError> {
    if !is_live(core, sid) {
        return Ok(());
    }
    close_tabs(core, sid);
    core.session_lifecycle()
        .close(core.clone(), sid.to_owned())
        .await
}

/// 그 세션이 직접 띄운, 정리 안 된 서브. 띄우는 중인 것이 있으면 끝나기를 기다린 뒤 센다.
async fn subs_under(core: &Core, ws: &str, sid: &str) -> Result<Vec<SessionMeta>, CoreError> {
    let lock = trees_lock(core, ws);
    let _held = lock.lock().await;
    Ok(workspace_store::list_sessions(core.paths(), ws)?
        .into_iter()
        .filter(|s| {
            s.parent_session_id.as_deref() == Some(sid)
                && s.agent_name.is_some()
                && s.cleaned_at.is_none()
        })
        .collect())
}

async fn agent_merge(c: CliCtx, args: Vec<String>) -> Result<String, CoreError> {
    let me = caller(&c)?;
    let name = args::parse(&args, &ONE_NAME)?.name("merge")?.to_owned();
    let name = name.as_str();
    let subs = list_subs(&me.core, &me.ws, &me.sid)?;
    let sub = find(&subs, name)?;
    check_name(name)?;
    let repo = base_dir(&me.core, &me.ws, &me.sid)?;
    let r = git::merge(&repo, &me.core.paths().tree_dir(&me.ws, name)).await?;
    let out = git::render_merge(name, &r);
    if r.applied {
        let patch = SessionPatch {
            merged_at: Some(now_iso()),
            ..Default::default()
        };
        // 이미 얹었으니 얹은 사실은 그대로 알리고, 머지 표시를 못 남긴 것을 덧붙여 실패로 낸다.
        if let Err(e) = workspace_store::update_session(&me.core, &me.ws, &sub.sid, patch).await {
            return Err(CoreError::new(
                e.kind,
                format!(
                    "{out}\n\n머지 표시를 남기지 못했다 — {}. 라운드 정리가 이 서브를 머지한 서브로 보지 못한다.",
                    e.message
                ),
            ));
        }
    }
    Ok(out)
}

// ─── 정리 ───

/// 서브의 정리 진행 기록 `sessions/<세션 id>.cleanup.json`(세션 기록 폴더 곁 — 기록 단계가 그 폴더를 지운 뒤에도 남는다).
fn cleanup_progress(core: &Core, ws: &str, sid: &str) -> PathBuf {
    core.paths()
        .sessions_dir(ws)
        .join(format!("{sid}.cleanup.json"))
}

/// 그 세션 탭을 닫으라고 모든 화면에 알린다. 세션을 끝내기 직전에 부른다 — 끝난 뒤에 알리면 탭이 닫힐 때까지 끝난 PTY 화면이
/// 보인다(spec/03 7.4절).
pub(crate) fn close_tabs(core: &Core, sid: &str) {
    core.emit_all(Event::SessionCloseTab(SessionRef {
        session_id: sid.to_owned(),
    }));
}

/// 서브와 그 아래 서브를 정리한다(spec/02 4.13절): 자신의 프로세스를 끝내고, 아래 서브를 정리한 뒤 자신을 정리한다. 아래 서브
/// 하나라도 끝까지 가지 못하면 거기서 멈추고 자신은 남긴다. 영수증은 정리한 순서대로다(멈췄으면 마지막 것이 실패다).
async fn cleanup_tree(
    core: &Core,
    ws: &str,
    sid: &str,
    name: &str,
) -> Result<Vec<cleanup::Receipt>, CoreError> {
    let mut receipts = vec![];
    let orchestrator = workspace_store::get_session(core.paths(), ws, sid)?.agent_role
        == Some(AgentRole::Orchestrator);
    if orchestrator {
        stop_one(core, sid).await?;
        for s in subs_under(core, ws, sid).await? {
            let child = s.agent_name.as_deref().unwrap_or_default();
            let r = cleanup_sub(core, ws, &s.session_id, child).await?;
            let ok = r.ok;
            receipts.push(r);
            if !ok {
                return Ok(receipts);
            }
        }
    }
    receipts.push(cleanup_sub(core, ws, sid, name).await?);
    Ok(receipts)
}

fn render_receipts(receipts: &[cleanup::Receipt]) -> String {
    receipts
        .iter()
        .map(cleanup::render)
        .collect::<Vec<_>>()
        .join("\n\n")
}

/// 서브 하나를 정리한다(그 서브의 세션 줄 안에서). 끝까지 갔으면 `session.removed`를 보낸다.
async fn cleanup_sub(
    core: &Core,
    ws: &str,
    sid: &str,
    name: &str,
) -> Result<cleanup::Receipt, CoreError> {
    check_name(name)?;
    let repo = workspace_path(core, ws)?;
    let tree = core.paths().tree_dir(ws, name);
    let progress = cleanup_progress(core, ws, sid);
    let receipt = core
        .queues()
        .session(sid)
        .run(|| async {
            let hooks = cleanup::Hooks {
                stop: Box::new(|| {
                    close_tabs(core, sid);
                    Box::pin(
                        core.session_lifecycle()
                            .close_in_lane(core.clone(), sid.to_owned()),
                    )
                }),
                record: Box::new(|| {
                    Box::pin(async {
                        match std::fs::remove_dir_all(core.paths().session_dir(ws, sid)) {
                            Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                                return Err(CoreError::from(e));
                            }
                            _ => {}
                        }
                        let now = now_iso();
                        let patch = SessionPatch {
                            closed_at: Some(Some(now.clone())),
                            cleaned_at: Some(now),
                            ..Default::default()
                        };
                        workspace_store::update_session(core, ws, sid, patch).await
                    })
                }),
            };
            let receipt = cleanup::run(
                cleanup::Target {
                    name,
                    repo: &repo,
                    tree: &tree,
                    progress: Some(&progress),
                },
                hooks,
            )
            .await;
            // 되살리기 SHA는 영수증에만 남는다. 로그에 남긴 뒤 진행 기록을 지운다(부르는 쪽이 받기 전에 죽어도 로그에 남는다).
            if receipt.ok {
                cleanup::finish_progress(&progress, &receipt);
                forget_code_graph(core, ws, name).await;
            }
            receipt
        })
        .await?;
    if receipt.ok {
        core.emit_all(Event::SessionRemoved(SessionRef {
            session_id: sid.to_owned(),
        }));
    }
    core.session_meta_changed(ws);
    Ok(receipt)
}

async fn agent_close(c: CliCtx, args: Vec<String>) -> Result<String, CoreError> {
    let me = caller(&c)?;
    let core = &me.core;
    let a = args::parse(
        &args,
        &Shape {
            positional: 1,
            flags: &["--round"],
            values: &[],
        },
    )?;
    let named = match (a.name_opt(), a.has("--round")) {
        (Some(_), true) => {
            return Err(CoreError::invalid(
                "agent close에는 서브 이름과 --round 중 하나만 온다",
            ));
        }
        (None, false) => {
            return Err(CoreError::invalid(
                "agent close에는 서브 이름이 오거나 --round가 온다",
            ));
        }
        (name, _) => name,
    };
    let Some(name) = named else {
        let children: Vec<cleanup::RoundCandidate> =
            workspace_store::list_sessions(core.paths(), &me.ws)?
                .into_iter()
                .filter(|s| s.parent_session_id.as_deref() == Some(me.sid.as_str()))
                .filter_map(|s| {
                    Some(cleanup::RoundCandidate {
                        name: s.agent_name?,
                        session_id: s.session_id,
                        merged_at: s.merged_at,
                        cleaned_at: s.cleaned_at,
                        round_kept_at: s.round_kept_at,
                    })
                })
                .collect();
        let (remove, keep) = cleanup::plan_round(&children);
        let mut out = vec![];
        for t in &remove {
            out.push(render_receipts(
                &cleanup_tree(core, &me.ws, &t.session_id, &t.name).await?,
            ));
        }
        if let Some(k) = &keep {
            let patch = SessionPatch {
                round_kept_at: Some(now_iso()),
                ..Default::default()
            };
            workspace_store::update_session(core, &me.ws, &k.session_id, patch).await?;
            out.push(format!(
                "{}은 남겼다 — 원본에 얹은 줄기라 이어서 시킬 수 있다. 다음 라운드를 정리할 때 함께 지워진다.",
                k.name
            ));
        }
        if out.is_empty() {
            return Ok("지울 서브가 없다.".to_owned());
        }
        return Ok(out.join("\n\n"));
    };
    let subs = list_subs(core, &me.ws, &me.sid)?;
    let sub = find(&subs, name)?;
    Ok(render_receipts(
        &cleanup_tree(core, &me.ws, &sub.sid, name).await?,
    ))
}

/// 정리 표시가 남은 서브에 아직 있는 진행 기록을 처리한다(영수증을 로그에 남기고 지운다): 정리 표시를 남긴 뒤 영수증을 로그에
/// 남기기 전에 죽었거나 기록을 지우지 못한 경우다. 서브마다 그 세션 줄 안에서 하고, 하나가 안 돼도 나머지를 한다.
pub async fn recover_cleanup_progress(core: &Core, ws: &str) {
    let sessions = match workspace_store::list_sessions(core.paths(), ws) {
        Ok(l) => l,
        Err(e) => {
            tracing::warn!(ws, "정리 진행 기록 복구: 세션 명부를 못 읽었다: {e}");
            return;
        }
    };
    for s in sessions {
        let (Some(name), Some(_)) = (s.agent_name, s.cleaned_at) else {
            continue;
        };
        let progress = cleanup_progress(core, ws, &s.session_id);
        let r = core
            .queues()
            .session(&s.session_id)
            .run(|| async { cleanup::recover_leftover(&name, &progress) })
            .await
            .and_then(|r| r);
        if let Err(e) = r {
            tracing::warn!(name, "정리 진행 기록 복구: 처리하지 못해 남겨 둔다: {e}");
        }
    }
}

/// 격리 서브의 코드 색인을 지운다.
async fn forget_code_graph(core: &Core, ws: &str, name: &str) {
    let db = core.paths().code_graph_db(ws, Some(name));
    core.graph().forget(&db).await;
}

/// 세션 기록 없이 `trees/`에 남은 폴더(고아)를 정리한다. 정리한 이름들.
pub async fn sweep_orphans(core: &Core, ws: &str, repo: &Path) -> Vec<String> {
    let lock = trees_lock(core, ws);
    let _held = lock.lock().await;
    let known: Vec<String> = match workspace_store::list_sessions(core.paths(), ws) {
        Ok(l) => l.into_iter().filter_map(|s| s.agent_name).collect(),
        Err(e) => {
            tracing::warn!(ws, "고아 청소: 세션 명부를 못 읽었다: {e}");
            return vec![];
        }
    };
    let Ok(rd) = std::fs::read_dir(core.paths().trees_dir(ws)) else {
        return vec![];
    };
    let mut entries: Vec<String> = rd
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| !known.contains(n))
        .collect();
    entries.sort();
    let mut swept = vec![];
    for name in entries {
        if check_name(&name).is_err() {
            tracing::warn!(name, "고아 청소: 이름이 틀려 건너뛴다");
            continue;
        }
        let tree = core.paths().tree_dir(ws, &name);
        // 이 저장소의 `ergane/<이름>` worktree로 등록된 실제 폴더만 지운다(사용자 worktree·심링크는 남긴다).
        match git::owns_worktree(repo, &tree, &name).await {
            Ok(true) => {}
            Ok(false) => {
                tracing::warn!(name, "고아 청소: 서브 worktree가 아니라 건너뛴다");
                continue;
            }
            Err(e) => {
                tracing::warn!(name, "고아 청소: 소유를 확인하지 못해 건너뛴다: {e}");
                continue;
            }
        }
        let noop = || -> BoxFuture<'_, Result<(), CoreError>> { Box::pin(async { Ok(()) }) };
        let r = cleanup::run(
            cleanup::Target {
                name: &name,
                repo,
                tree: &tree,
                progress: None,
            },
            cleanup::Hooks {
                stop: Box::new(noop),
                record: Box::new(noop),
            },
        )
        .await;
        if r.ok {
            forget_code_graph(core, ws, &name).await;
            swept.push(name);
        } else {
            tracing::warn!(name, "고아 청소 실패: {}", r.error.unwrap_or_default());
        }
    }
    swept
}

// ─── 모델표 ───

async fn agent_models(c: CliCtx, args: Vec<String>) -> Result<String, CoreError> {
    let a = args::parse(
        &args,
        &Shape {
            positional: 0,
            flags: &[],
            values: &["--harness"],
        },
    )?;
    let hs = args::harnesses(a.opt("--harness"), &Harness::ALL)?;
    let table = crate::models::table(&c.core, &hs).await;
    Ok(crate::models::render_table(&table, now_ms()))
}

async fn agent_models_set(c: CliCtx, args: Vec<String>) -> Result<String, CoreError> {
    let p = args::model_score(&args)?;
    crate::models::set(&c.core, p).await
}

// ─── SubagentOps ───

struct Ops;

impl SubagentOps for Ops {
    fn cleanup(
        &self,
        core: Core,
        workspace_id: String,
        session_id: String,
    ) -> BoxFuture<'static, Result<Vec<crate::protocol::SubReceipt>, CoreError>> {
        Box::pin(async move {
            let meta = workspace_store::get_session(core.paths(), &workspace_id, &session_id)?;
            let name = meta
                .agent_name
                .ok_or_else(|| CoreError::invalid(format!("서브가 아니다: {session_id}")))?;
            let done = cleanup_tree(&core, &workspace_id, &session_id, &name).await?;
            if done.iter().any(|r| !r.ok) {
                return Err(
                    CoreError::failed(render_receipts(&done)).with_text("agent.cleanup-failed", [])
                );
            }
            Ok(done
                .iter()
                .map(|r| crate::protocol::SubReceipt {
                    name: r.name.clone(),
                    isolated: r.isolated,
                    ok: true,
                    text: cleanup::render(r),
                    branch: r
                        .isolated
                        .then(|| format!("{}{}", crate::git::AGENT_BRANCH_PREFIX, r.name)),
                    sha: r.recovery_sha.clone(),
                })
                .collect())
        })
    }

    fn subs_of(
        &self,
        core: Core,
        workspace_id: String,
        main_session_id: String,
    ) -> BoxFuture<'static, Result<Vec<String>, CoreError>> {
        Box::pin(async move {
            Ok(workspace_store::list_sessions(core.paths(), &workspace_id)?
                .into_iter()
                .filter(|s| {
                    s.parent_session_id.as_deref() == Some(main_session_id.as_str())
                        && s.agent_name.is_some()
                        && s.cleaned_at.is_none()
                })
                .map(|s| s.session_id)
                .collect())
        })
    }
}

// ─── 등록 ───

pub fn register(r: &mut Registry) {
    r.provide_subagent_ops(Arc::new(Ops));
    r.cli("agent start", |c, a| async move {
        done(agent_start(c, a).await)
    });
    r.cli_read(
        "agent list",
        |c, a| async move { done(agent_list(c, a).await) },
    );
    r.cli_read("agent check", |c, a| async move {
        match agent_check(c, a).await {
            Ok((s, code)) => CliRunResult {
                exit_code: code,
                ..CliRunResult::ok(format!("{s}\n"))
            },
            Err(e) => done(Err(e)),
        }
    });
    r.cli(
        "agent read",
        |c, a| async move { done(agent_read(c, a).await) },
    );
    r.cli_read(
        "agent diff",
        |c, a| async move { done(agent_diff(c, a).await) },
    );
    r.cli(
        "agent send",
        |c, a| async move { done(agent_send(c, a).await) },
    );
    r.cli(
        "agent stop",
        |c, a| async move { done(agent_stop(c, a).await) },
    );
    r.cli("agent merge", |c, a| async move {
        done(agent_merge(c, a).await)
    });
    r.cli("agent close", |c, a| async move {
        done(agent_close(c, a).await)
    });
    r.cli("session new", |c, a| async move {
        done(session_new(c, a).await)
    });
    r.cli("session pin", |c, a| async move {
        done(session_pin(c, a).await)
    });
    r.cli_read("agent models", |c, a| async move {
        done(agent_models(c, a).await)
    });
    r.cli("agent models set", |c, a| async move {
        done(agent_models_set(c, a).await)
    });

    // 화면이 워크스페이스를 처음 열 때 정리 표시 뒤 남은 진행 기록을 처리하고 고아 worktree를 청소한다(spec/02 4.13절). git이 오래 걸릴 수 있어 워크스페이스 줄을
    // 쥔 등록 처리기 안에서 기다리지 않고 따로 돈다. 정리한 것이 있으면 그 워크스페이스를 연 화면에 알린다.
    r.on_workspace_registered(|core, w| async move {
        let Ok(op) = core.begin_op(true) else {
            return Ok(());
        };
        tokio::spawn(async move {
            let _op = op;
            recover_cleanup_progress(&core, &w.workspace_id).await;
            let swept = sweep_orphans(&core, &w.workspace_id, &w.workspace_path).await;
            if !swept.is_empty() {
                // 등록은 그 폴더를 알린 화면의 목록 갱신보다 먼저 끝난다. 그 화면이 목록에 오를 때까지 잠깐 기다린다.
                for _ in 0..20 {
                    if !core.workspace_hosts(&w.workspace_id).is_empty() {
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }
                core.notify(
                    NoticeTarget::WorkspaceHosts(w.workspace_id.clone()),
                    NewNotice {
                        kind: NoticeKind::OrphanTreesCleaned,
                        harness: None,
                        message: format!(
                            "남은 서브 worktree {}개를 정리했다: {}",
                            swept.len(),
                            swept.join(", ")
                        ),
                        text: Text::new(
                            "agent.worktrees-cleaned",
                            [
                                ("count", swept.len().to_string()),
                                ("names", swept.join(", ")),
                            ],
                        ),
                        actions: vec![],
                    },
                );
            }
        });
        Ok(())
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::ListedModel;
    use Harness::{Agy, Claude, Codex};

    fn row(id: &str, efforts: &[&str]) -> ListedModel {
        ListedModel {
            id: id.to_owned(),
            efforts: efforts.iter().map(|e| (*e).to_owned()).collect(),
            aliases: vec![],
        }
    }

    /// 하니스마다 정해 둔 목록을 내고, 조회한 하니스를 적는 가짜 조회.
    fn fake(
        seen: Arc<Mutex<Vec<Harness>>>,
    ) -> impl Fn(Harness) -> BoxFuture<'static, Result<Vec<ListedModel>, CoreError>> {
        move |h| {
            seen.lock().unwrap().push(h);
            let rows = match h {
                Claude => vec![row("claude-opus-5-5", &["low", "high", "max"])],
                Codex => vec![row("gpt-6-luna", &["low", "medium"])],
                Agy => vec![row("gemini-4-carbon", &[])],
                Harness::Opencode | Harness::Hermes => vec![],
            };
            Box::pin(async move { Ok(rows) })
        }
    }

    fn map(pairs: &[(Harness, &str)]) -> BTreeMap<Harness, String> {
        pairs.iter().map(|(h, v)| (*h, (*v).to_owned())).collect()
    }

    // 잡는 결함: `--effort`를 생략한 서브를 effort 없이 띄우거나, 모델이 받지 않는 high를 넘기거나, 모델을 주지 않은
    // 하니스까지 목록을 조회하거나, 준 effort를 기본값으로 덮는다.
    // 기대값 출처: spec/02 4.9절 '모델과 effort'(생략하면 high, 준 모델의 effort 목록에 high가 없으면 effort 없이,
    // --model이 없으면 목록을 보지 않고 high, 모델을 받은 하니스만 목록을 받아 검사).
    #[tokio::test]
    async fn launch_effort_defaults_to_high() {
        let seen = Arc::new(Mutex::new(vec![]));
        let got = check_models(
            &[Claude, Codex, Agy],
            &map(&[(Claude, "claude-opus-5-5"), (Codex, "gpt-6-luna")]),
            &BTreeMap::new(),
            fake(seen.clone()),
        )
        .await
        .unwrap();
        assert_eq!(got, map(&[(Claude, "high"), (Agy, "high")]));
        let mut seen = seen.lock().unwrap().clone();
        seen.sort();
        assert_eq!(seen, [Claude, Codex], "모델을 받은 하니스만 조회한다");

        let got = check_models(
            &[Claude],
            &map(&[(Claude, "claude-opus-5-5")]),
            &map(&[(Claude, "max")]),
            fake(Arc::default()),
        )
        .await
        .unwrap();
        assert_eq!(got, map(&[(Claude, "max")]));
    }

    // 잡는 결함: 하니스 여럿 중 하나의 모델만 틀렸을 때 나머지를 띄우거나(검사가 하니스마다 따로 통과), 걸린 사유를 빠뜨린다.
    // 기대값 출처: spec/02 4.9절 '하나라도 걸리면 아무것도 띄우지 않는다'와 표의 문구.
    #[tokio::test]
    async fn one_bad_model_refuses_all() {
        let e = check_models(
            &[Claude, Codex],
            &map(&[(Claude, "claude-opus-5-5"), (Codex, "no-such")]),
            &BTreeMap::new(),
            fake(Arc::default()),
        )
        .await
        .unwrap_err();
        assert_eq!(
            e.message,
            "codex에 no-such 모델이 없다. 받는 모델: gpt-6-luna. 전체는 agent models로 본다"
        );
    }
}
