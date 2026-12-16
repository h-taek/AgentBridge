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
//!   이 잠금을 쥔 채 세션 줄(새 세션)·워크스페이스 줄을 잡는다. 반대로 쓰기 줄을 쥔 채 이 잠금을 잡지 않는다.
//! - 정리 하나는 그 서브의 세션 줄 안에서 한다(PTY 끝내기는 `close_in_lane`, 기록은 워크스페이스 줄).

pub mod args;
pub mod cleanup;
mod codex_config;
pub mod names;
pub(crate) mod report;

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;

use crate::contracts::{NewSession, SubagentOps};
use crate::core::{Core, NewNotice, NoticeTarget};
use crate::error::CoreError;
use crate::fsutil::now_iso;
use crate::git;
use crate::harness::Harness;
use crate::protocol::{CliRunResult, Event, NoticeKind, SessionRef};
use crate::registry::{BoxFuture, CliCtx, Registry};
use crate::sessions::list::{iso_ms, now_ms, read_at};
use crate::types::{SessionActivity, SessionKind, SessionMeta};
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

// ─── 공용 ───

/// CLI 결과: 성공은 글 + 개행, 실패는 `agentbridge: <문구>`와 종료 코드 2.
fn done(r: Result<String, CoreError>) -> CliRunResult {
    match r {
        Ok(s) => CliRunResult::ok(format!("{s}\n")),
        Err(e) => CliRunResult::err(format!("agentbridge: {}\n", e.message), 2),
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
    workspace_store::read_workspace(core.paths(), ws, &now_iso())?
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

/// 세션 기록에 부모가 있으면 서브다. 기록을 못 찾으면 메인으로 본다.
fn is_sub(sessions: &[SessionMeta], sid: &str) -> bool {
    sessions
        .iter()
        .any(|s| s.session_id == sid && s.parent_session_id.is_some())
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
    activity: SessionActivity,
    unread: bool,
}

fn list_subs(core: &Core, ws: &str, caller: &str) -> Result<Vec<SubRow>, CoreError> {
    let p = core.paths();
    let hub = crate::sessions::hub_of(core);
    Ok(workspace_store::list_sessions(p, ws)?
        .into_iter()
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
            SubRow {
                name: s.agent_name.clone().unwrap_or_default(),
                unread: report::is_unread(
                    &p.turn_signal_json(ws, &s.session_id),
                    &p.report_read_json(ws, &s.session_id),
                ),
                title: s.title.clone().unwrap_or_else(|| harness.clone()),
                harness,
                sub_model: s.sub_model.clone(),
                sub_effort: s.sub_effort.clone(),
                running: live.is_some(),
                activity,
                sid: s.session_id,
            }
        })
        .collect())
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
    match s.activity {
        SessionActivity::Running => "도는 중",
        SessionActivity::Unknown => {
            "모름 — 출력이 멈춘 지 오래다. 끊겼을 수 있으니 열어 보거나 지침을 다시 보낸다"
        }
        SessionActivity::Done => "턴 끝남",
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

fn woke(done: &[&SubRow], stuck: &[&SubRow]) -> String {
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

/// 마지막 턴이 완료 신호로 닫혔는가(시작 표시 뒤에 완료 신호가 있다).
fn last_turn_completed(core: &Core, ws: &str, sid: &str) -> bool {
    let p = core.paths();
    let start = read_at(&p.turn_start_json(ws, sid));
    match report::read_signal(&p.turn_signal_json(ws, sid)) {
        Some((true, at)) => start.is_none_or(|s| at >= s),
        _ => false,
    }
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

async fn agent_check(c: CliCtx, args: Vec<String>) -> Result<String, CoreError> {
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
    loop {
        if !first {
            tokio::time::sleep(WAIT_POLL).await;
        }
        let subs = list_subs(&me.core, &me.ws, &me.sid)?;
        let done: Vec<&SubRow> = subs.iter().filter(|s| s.unread).collect();
        let stuck: Vec<&SubRow> = subs
            .iter()
            .filter(|s| !s.unread && s.activity == SessionActivity::Unknown)
            .collect();
        if !done.is_empty() || !stuck.is_empty() {
            return Ok(woke(&done, &stuck));
        }
        if !wait || tokio::time::Instant::now() >= deadline {
            return empty_check(&me.core, &me.ws, &subs, wait);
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
    let repo = workspace_path(&me.core, &me.ws)?;
    let d = git::subagent_diff(&repo, &me.core.paths().tree_dir(&me.ws, name)).await?;
    if d.snapshot.files.is_empty() {
        return Ok(format!(
            "{name}: 바뀐 파일이 없다.{}",
            if d.isolated {
                ""
            } else {
                " 원본 폴더에서 돌았으므로 파일을 안 고치는 일이었을 수 있다."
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
            "## {name} ({}) 의 변경 — 원본 폴더의 지금 상태. 이 서브가 아니라 너와 사용자가 고친 것도 함께 들어 있다",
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
/// 부르고, 지우기 전에 그것이 이 저장소의 `agentbridge/<이름>` worktree인지 다시 확인한다.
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
/// 준 effort가 있으면 그것, 아니면 띄울 모델(준 모델, 없으면 `defaults`의 하니스 설정 기본 모델)의 effort 목록에 `high`가
/// 있을 때 `high`(없거나 effort를 받지 않는 모델이면 effort 없이). 기본 모델을 모르거나, 그 목록을 받지 못했거나, 목록에서
/// 그 모델을 찾지 못하면 `high`다 — 기본 모델은 검사 대상이 아니라 조회 실패로 띄우기를 막지 않는다. 목록 조회는
/// `lookup`(시험이 바꿔 끼운다)으로 모델을 준 하니스와 기본 모델을 아는 하니스마다 동시에 한다.
async fn check_models<F, Fut>(
    harnesses: &[Harness],
    models: &BTreeMap<Harness, String>,
    efforts: &BTreeMap<Harness, String>,
    defaults: &BTreeMap<Harness, String>,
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
        .filter(|h| models.contains_key(h) || defaults.contains_key(h))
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
        let accepts_default = |row: &crate::models::ListedModel| {
            row.efforts
                .iter()
                .any(|e| e == DEFAULT_EFFORT)
                .then(|| DEFAULT_EFFORT.to_owned())
        };
        let effort = match (efforts.get(h), models.get(h), defaults.get(h)) {
            (Some(e), _, _) => Some(e.clone()),
            (None, Some(m), _) => rows
                .and_then(|rows| rows.iter().find(|r| &r.id == m))
                .and_then(accepts_default),
            (None, None, Some(d)) => match rows.and_then(|rows| find_default(rows, d)) {
                Some(row) => accepts_default(row),
                None => Some(DEFAULT_EFFORT.to_owned()),
            },
            (None, None, None) => Some(DEFAULT_EFFORT.to_owned()),
        };
        if let Some(e) = effort {
            out.insert(*h, e);
        }
    }
    Ok(out)
}

/// 목록에서 하니스 설정의 기본 모델 행. 설정에는 전체 이름, 별칭(claude `opus`), effort 꼬리가 붙은 id(agy
/// `<이름>-<effort>`)가 적힐 수 있다.
fn find_default<'a>(
    rows: &'a [crate::models::ListedModel],
    model: &str,
) -> Option<&'a crate::models::ListedModel> {
    rows.iter().find(|r| {
        r.id == model
            || r.aliases.iter().any(|a| a == model)
            || r.efforts.iter().any(|e| format!("{}-{e}", r.id) == model)
    })
}

/// `--model` 없이 띄울 하니스의 설정 기본 모델(research/03 3절 표의 '정하는 곳'): claude `settings.json`의 `model`,
/// codex `config.toml`(`launch_args`는 설정 `launchArgs.codex`: 적용될 프로필을 고른다. [`codex_config::default_model`]),
/// agy `antigravity-cli/settings.json`의 `model`. 못 읽거나 없으면 없다.
fn settings_default_model(
    home: &crate::paths::HomeEnv,
    h: Harness,
    launch_args: &[String],
) -> Option<String> {
    let json_model = |p: PathBuf| {
        let v: serde_json::Value = serde_json::from_slice(&std::fs::read(p).ok()?).ok()?;
        v["model"]
            .as_str()
            .map(str::trim)
            .filter(|m| !m.is_empty())
            .map(str::to_owned)
    };
    match h {
        Harness::Claude => json_model(home.claude_dir().join("settings.json")),
        Harness::Agy => json_model(home.gemini_dir().join("antigravity-cli/settings.json")),
        Harness::Codex => {
            // 실제 기동에 넘기는 인자만 본다(금지 인자는 기동 때 빠진다).
            let kept = crate::launch_args::filter_launch_args(h, launch_args).kept;
            // `--profile <이름>`은 `~/.codex/<이름>.config.toml`(파일형 프로필)에도 적용된다. 그 파일의 `model`이 가장 앞선다
            // (그다음 `[profiles.<이름>]`, 맨 위 `model`). 우선순위는 근거 없이 고른 순서다(research/01 3절은 파일이 적용된다는 것까지).
            if let Some(name) = codex_config::launch_profile_name(&kept)
                .filter(|n| !n.is_empty() && !n.contains(['/', '\\']) && n != "..")
            {
                let file = home.codex_dir().join(format!("{name}.config.toml"));
                if let Ok(text) = std::fs::read_to_string(file) {
                    match codex_config::file_profile_model(&text) {
                        codex_config::FileProfileModel::Set(m) => return Some(m),
                        codex_config::FileProfileModel::Unknown => return None,
                        codex_config::FileProfileModel::Unset => {}
                    }
                }
            }
            let toml =
                std::fs::read_to_string(home.codex_dir().join("config.toml")).unwrap_or_default();
            codex_config::default_model(&toml, &kept)
        }
    }
}

/// 실제 하니스에서 모델 목록을 받는다.
fn lookup_models(
    core: &Core,
) -> impl Fn(Harness) -> BoxFuture<'static, Result<Vec<crate::models::ListedModel>, CoreError>> {
    let version = core.version().to_owned();
    move |h| {
        let version = version.clone();
        Box::pin(async move { crate::models::lookup(h, &version).await })
    }
}

struct StartReq {
    prompt: String,
    title: String,
    harnesses: Vec<Harness>,
    models: BTreeMap<Harness, String>,
    efforts: BTreeMap<Harness, String>,
    isolate: bool,
}

fn parse_start(args: &[String]) -> Result<StartReq, CoreError> {
    let a = args::parse(
        args,
        &Shape {
            positional: 0,
            flags: &["--isolate"],
            values: &["--title", "--prompt", "--harness", "--model", "--effort"],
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
    Ok(StartReq {
        prompt: prompt.to_owned(),
        title: title.to_owned(),
        harnesses,
        models,
        efforts,
        isolate: a.has("--isolate"),
    })
}

async fn agent_start(c: CliCtx, args: Vec<String>) -> Result<String, CoreError> {
    let me = caller(&c)?;
    let req = parse_start(&args)?;
    let core = &me.core;
    if is_sub(
        &workspace_store::list_sessions(core.paths(), &me.ws)?,
        &me.sid,
    ) {
        return Err(CoreError::not_allowed(NESTED_REFUSAL));
    }
    let settings = core.settings();
    let defaults = req
        .harnesses
        .iter()
        .copied()
        .filter(|h| !req.models.contains_key(h))
        .filter_map(|h| {
            let model = settings_default_model(core.home(), h, settings.launch_args(h))?;
            Some((h, model))
        })
        .collect();
    let efforts = check_models(
        &req.harnesses,
        &req.models,
        &req.efforts,
        &defaults,
        lookup_models(core),
    )
    .await?;
    let repo = workspace_path(core, &me.ws)?;
    if req.isolate && !git::is_git_repo(&repo).await {
        return Err(CoreError::invalid(format!(
            "이 프로젝트는 git 저장소가 아니라 격리할 수 없다 ({}). --isolate 없이 띄우거나 먼저 git init 한다.",
            repo.display()
        )));
    }
    let lock = trees_lock(core, &me.ws);
    let _held = lock.lock().await;
    let names = issue_names(core, &me.ws, &repo, req.harnesses.len()).await?;
    let viewers = core.viewer_lookup().viewers(&me.sid);
    let mut spawned = vec![];
    for (h, name) in req.harnesses.iter().copied().zip(names) {
        let mut cwd = repo.clone();
        let mut prompt = req.prompt.clone();
        let tree = core.paths().tree_dir(&me.ws, &name);
        if req.isolate {
            let made = async {
                std::fs::create_dir_all(core.paths().trees_dir(&me.ws))?;
                git::add_worktree(&repo, &tree, &name).await
            }
            .await;
            if let Err(e) = made {
                // 만들지 못했으면 이 호출의 것이 없다. 같은 이름으로 이미 있던 것은 건드리지 않는다.
                tracing::warn!(name, "격리 서브의 worktree를 만들지 못했다: {e}");
                continue;
            }
            crate::trust::trust_isolated_worktree(core.home(), &tree);
            match git::list_missing_paths(&repo).await {
                Ok(missing) => {
                    prompt = format!(
                        "{}\n\n{prompt}",
                        git::isolation_preamble(&repo, &tree, &missing)
                    );
                }
                Err(e) => tracing::warn!(name, "누락 경로 목록을 못 읽어 안내문을 뺐다: {e}"),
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

async fn session_new(c: CliCtx, args: Vec<String>) -> Result<String, CoreError> {
    let me = caller(&c)?;
    let a = args::parse(
        &args,
        &Shape {
            positional: 0,
            flags: &[],
            values: &["--harness"],
        },
    )?;
    let raw = a.opt("--harness");
    if raw.is_some_and(|h| h.contains(',')) {
        return Err(CoreError::invalid("session new는 하니스를 하나만 받는다"));
    }
    let core = &me.core;
    let sessions = workspace_store::list_sessions(core.paths(), &me.ws)?;
    if is_sub(&sessions, &me.sid) {
        return Err(CoreError::not_allowed(NESTED_REFUSAL));
    }
    let own = sessions
        .iter()
        .find(|s| s.session_id == me.sid)
        .and_then(|s| s.model)
        .unwrap_or(Harness::Claude);
    let harness = args::harnesses(raw, &[own])?[0];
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
        return Err(not_running(name));
    }
    match crate::sessions::send_prompt(&me.core, &sub.sid, prompt).await {
        Ok(()) => Ok(format!("{name}에 지침을 보냈다.")),
        Err(e) if e.kind == crate::error::ErrorKind::NotFound => Err(not_running(name)),
        Err(e) => Err(e),
    }
}

fn not_running(name: &str) -> CoreError {
    CoreError::failed(format!(
        "{name}은 지금 도는 세션이 아니다. 탭이 닫혔으면 끝난 것이다."
    ))
}

async fn agent_stop(c: CliCtx, args: Vec<String>) -> Result<String, CoreError> {
    let me = caller(&c)?;
    let name = args::parse(&args, &ONE_NAME)?.name("stop")?.to_owned();
    let name = name.as_str();
    let subs = list_subs(&me.core, &me.ws, &me.sid)?;
    let sub = find(&subs, name)?;
    if !sub.running {
        return Ok(format!("{name}은 이미 끝나 있다."));
    }
    me.core
        .session_lifecycle()
        .close(me.core.clone(), sub.sid.clone())
        .await?;
    Ok(format!("{name}을 끝냈다."))
}

async fn agent_merge(c: CliCtx, args: Vec<String>) -> Result<String, CoreError> {
    let me = caller(&c)?;
    let name = args::parse(&args, &ONE_NAME)?.name("merge")?.to_owned();
    let name = name.as_str();
    let subs = list_subs(&me.core, &me.ws, &me.sid)?;
    let sub = find(&subs, name)?;
    check_name(name)?;
    let repo = workspace_path(&me.core, &me.ws)?;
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

/// 서브 하나를 정리한다(그 서브의 세션 줄 안에서). 끝까지 갔으면 `session.removed`를 보낸다.
pub async fn cleanup_sub(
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
            out.push(cleanup::render(
                &cleanup_sub(core, &me.ws, &t.session_id, &t.name).await?,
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
    Ok(cleanup::render(
        &cleanup_sub(core, &me.ws, &sub.sid, name).await?,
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
        // 이 저장소의 `agentbridge/<이름>` worktree로 등록된 실제 폴더만 지운다(사용자 worktree·심링크는 남긴다).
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
    ) -> BoxFuture<'static, Result<crate::protocol::SubReceipt, CoreError>> {
        Box::pin(async move {
            let meta = workspace_store::get_session(core.paths(), &workspace_id, &session_id)?;
            let name = meta
                .agent_name
                .ok_or_else(|| CoreError::invalid(format!("서브가 아니다: {session_id}")))?;
            let r = cleanup_sub(&core, &workspace_id, &session_id, &name).await?;
            if r.ok {
                Ok(crate::protocol::SubReceipt {
                    name: r.name.clone(),
                    isolated: r.isolated,
                    ok: true,
                    text: cleanup::render(&r),
                })
            } else {
                Err(CoreError::failed(cleanup::render(&r)))
            }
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
        done(agent_check(c, a).await)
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
            };
            Box::pin(async move { Ok(rows) })
        }
    }

    fn map(pairs: &[(Harness, &str)]) -> BTreeMap<Harness, String> {
        pairs.iter().map(|(h, v)| (*h, (*v).to_owned())).collect()
    }

    // 잡는 결함: `--effort`를 생략한 서브를 effort 없이 띄우거나, 모델이 받지 않는 high를 넘기거나, 모델도 설정 기본 모델도
    // 없는 하니스까지 목록을 조회하거나, 준 effort를 기본값으로 덮는다.
    // 기대값 출처: spec/02 4.9절 '모델과 effort'(생략하면 high, 기본 모델로 뜰 때도 같다, 그 모델의 effort 목록에 high가
    // 없으면 effort 없이, 모델을 받은 하니스만 목록을 받아 검사).
    #[tokio::test]
    async fn launch_effort_defaults_to_high() {
        let seen = Arc::new(Mutex::new(vec![]));
        let got = check_models(
            &[Claude, Codex, Agy],
            &map(&[(Claude, "claude-opus-5-5"), (Codex, "gpt-6-luna")]),
            &BTreeMap::new(),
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
            &BTreeMap::new(),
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

    // 잡는 결함: `--model` 없이 띄울 때 하니스 설정의 기본 모델이 effort를 받지 않거나 목록에 high가 없는데도 high를 넘긴다
    // (목록을 안 보고 무조건 high). 별칭(claude `opus`)·effort 꼬리(agy `<이름>-<effort>`)로 적힌 기본 모델을 목록에서 못
    // 찾는다. 기본 모델의 목록 조회 실패로 띄우기를 막거나 effort를 빼 버린다.
    // 기대값 출처: spec/02 4.9절 '기본 모델로 뜰 때도 같다 … effort 목록에 high가 없으면 effort 없이'. 조회 실패·목록에 없음은
    // spec이 정하지 않아 '기본 모델을 모를 때'와 같은 high(F1-3 지시).
    #[tokio::test]
    async fn default_model_decides_effort() {
        let lookup = |agy: Result<Vec<ListedModel>, CoreError>| {
            move |h| {
                let rows = match h {
                    Claude => Ok(vec![
                        ListedModel {
                            aliases: vec!["opus".to_owned()],
                            ..row("claude-opus-5-5", &["low", "high"])
                        },
                        row("claude-haiku-old", &[]),
                    ]),
                    Codex => Ok(vec![row("gpt-6-luna", &["low", "medium"])]),
                    Agy => agy.clone(),
                };
                Box::pin(async move { rows }) as BoxFuture<'static, _>
            }
        };
        let all = [Claude, Codex, Agy];
        let got = check_models(
            &all,
            &BTreeMap::new(),
            &BTreeMap::new(),
            &map(&[
                (Claude, "claude-haiku-old"),
                (Codex, "gpt-6-luna"),
                (Agy, "gemini-4-carbon"),
            ]),
            lookup(Err(CoreError::failed("agy models 실패"))),
        )
        .await
        .unwrap();
        assert_eq!(got, map(&[(Agy, "high")]));

        let got = check_models(
            &all,
            &BTreeMap::new(),
            &BTreeMap::new(),
            &map(&[(Claude, "opus"), (Agy, "gemini-4-carbon-medium")]),
            lookup(Ok(vec![row("gemini-4-carbon", &["medium"])])),
        )
        .await
        .unwrap();
        assert_eq!(got, map(&[(Claude, "high"), (Codex, "high")]));
    }

    // 잡는 결함: 기본 모델을 하니스 설정의 다른 자리(codex 첫 표 뒤의 `model`, 다른 파일)에서 읽거나, 맨 위 `profile`이 모델을
    // 바꾸는데도 맨 위 `model`을 믿거나(또는 프로필에 모델이 있는데 무조건 모른다고 하거나), 실제 기동 인자(설정
    // `launchArgs.codex`)의 `--profile`을 안 보고, 금지 인자(`-c model=…`)를 효력 있는 것으로 센다. 문법별 사례는
    // `codex_config`의 시험이 가른다.
    // 기대값 출처: research/03 3절 표의 '정하는 곳', G2-1 지시.
    #[test]
    fn default_model_comes_from_harness_settings() {
        let d = tempfile::tempdir().unwrap();
        let home = crate::paths::HomeEnv::isolated(d.path());
        for h in [Claude, Codex, Agy] {
            assert_eq!(settings_default_model(&home, h, &[]), None);
        }
        let write = |rel: &str, body: &str| {
            let p = d.path().join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, body).unwrap();
        };
        write(".claude/settings.json", r#"{"model":"opus"}"#);
        write(
            ".gemini/antigravity-cli/settings.json",
            r#"{"model":"gemini-4-carbon"}"#,
        );
        write(
            ".codex/config.toml",
            "approval_policy = \"never\"\nmodel = \"gpt-6-luna\" # 주석\n\n[profiles.fast]\nmodel = \"gpt-6-mini\"\n",
        );
        assert_eq!(
            settings_default_model(&home, Claude, &[]).as_deref(),
            Some("opus")
        );
        assert_eq!(
            settings_default_model(&home, Agy, &[]).as_deref(),
            Some("gemini-4-carbon")
        );
        assert_eq!(
            settings_default_model(&home, Codex, &[]).as_deref(),
            Some("gpt-6-luna")
        );
        write(
            ".codex/config.toml",
            "[profiles.fast]\nmodel = \"gpt-6-mini\"\n",
        );
        assert_eq!(settings_default_model(&home, Codex, &[]), None);
        write(
            ".codex/config.toml",
            "model = \"gpt-6-luna\"\nprofile = \"fast\"\n[profiles.fast]\nmodel = \"gpt-6-mini\"\n[profiles.slow]\nmodel = \"gpt-6-pro\"\n",
        );
        let args = |a: &[&str]| a.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        let codex = |a: &[&str]| settings_default_model(&home, Codex, &args(a));
        assert_eq!(codex(&[]).as_deref(), Some("gpt-6-mini"));
        assert_eq!(codex(&["--profile", "slow"]).as_deref(), Some("gpt-6-pro"));
        // 금지 인자(`-c model=…`)는 기동 때 빠지므로 기본 모델을 바꾸지 못한다.
        assert_eq!(codex(&["-c", "model=\"x\""]).as_deref(), Some("gpt-6-mini"));
    }

    // 잡는 결함: `--profile <이름>`이 적용하는 파일형 프로필(`~/.codex/<이름>.config.toml`)의 `model`을 안 읽어, config.toml에 모델이
    // 없거나 다르면 기본 모델을 모르는 것으로(또는 틀리게) 처리해 effort가 `high`로 폴백한다.
    // 기대값 출처: research/01 3절 codex 0.177.1(파일형 프로필이 `--profile`에 적용됨) + 라운드 2 재검토 G2-1. 우선순위(파일 > `[profiles.<이름>]` > 맨 위)는 근거 없이 고른 순서다.
    // 경우: 파일에만 model / 셋 다 있음 / 파일에 model이 없음 / 파일이 없음 / 프로필을 안 고름 / 경로가 섞인 이름.
    #[test]
    fn file_profile_model_applies_to_the_named_launch_profile() {
        let d = tempfile::tempdir().unwrap();
        let home = crate::paths::HomeEnv::isolated(d.path());
        let write = |rel: &str, body: &str| {
            let p = d.path().join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, body).unwrap();
        };
        let args = |a: &[&str]| a.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        let codex = |a: &[&str]| settings_default_model(&home, Codex, &args(a));

        // 파일에만 model: config.toml이 아예 없어도 읽는다.
        write(".codex/fast.config.toml", "model = \"gpt-6-mini\"\n");
        assert_eq!(codex(&["--profile", "fast"]).as_deref(), Some("gpt-6-mini"));
        assert_eq!(codex(&["-p", "fast"]).as_deref(), Some("gpt-6-mini"));
        // 프로필을 안 고르면 파일은 적용되지 않는다.
        assert_eq!(codex(&[]), None);
        // 셋 다 있으면 파일이 이긴다.
        write(
            ".codex/config.toml",
            "model = \"top\"\n[profiles.fast]\nmodel = \"in-table\"\n",
        );
        assert_eq!(codex(&["-p", "fast"]).as_deref(), Some("gpt-6-mini"));
        // 파일에 model이 없으면 표, 맨 위 순서로 넘어간다.
        write(".codex/fast.config.toml", "approval_policy = \"never\"\n");
        assert_eq!(codex(&["-p", "fast"]).as_deref(), Some("in-table"));
        // 파일이 없으면 기존 동작.
        assert_eq!(codex(&["-p", "other"]), None);
        // 경로가 섞인 이름은 파일로 읽지 않는다.
        write("escape.config.toml", "model = \"escaped\"\n");
        assert_eq!(codex(&["-p", "../escape"]), None);
    }
}
