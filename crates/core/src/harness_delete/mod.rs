//! 세션 삭제(`session.delete`)와 하니스 쪽 대화 데이터 삭제, 뜰 때 복구(spec/03 3.4·7.6절, spec/02 2.1절).
//!
//! 주인: B4-1.
//!
//! 삭제는 전부 되거나 전부 안 된다. 되돌릴 수 없는 단계는 하니스 명령(codex `delete`, agy `conversations clean`) 하나라, 그
//! 앞은 실패하면 되돌리고 그 뒤(`committed`)는 실패해도 끝까지 마친다. 진행은 `trash/<sessionId>/delete.json`에 먼저 적고
//! 움직이므로, core가 어디서 죽어도 다음에 뜰 때 소켓을 열기 전에 `recover`가 그 기록으로 마무리하거나 되돌린다.
//!
//! 줄: 1~6단계는 그 세션 줄 하나만 쥔다(세션을 끝내는 것은 `close_in_lane`). 세션 줄을 놓은 뒤 7단계에서 서브를 하나씩
//! `SubagentOps::cleanup`으로 정리하고(서브마다 자기 세션 줄), 워크스페이스 줄에서 기록을 지운다. 삭제가 끝날 때까지
//! `trash/<sessionId>/`가 있으므로 그 사이 `session.open`은 `not-found`, 다른 `session.delete`는 `busy`다.
//!
//! agy의 '다른 곳에서 쓰는 중' 검사는 `presence/<id>.lock`에 배타 잠금(`flock`)을 바로 잡아 보는 것이다. 실제 agy가 이
//! 방식으로 잠그는지는 재지 않았다(메인 List B). 이 core가 그 세션을 돌리고 있으면 잠금을 쥔 것이 우리 agy 자신이므로
//! 3단계에서 끝낸 뒤에 본다.

use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::adapter::HarnessLocator;
use crate::cli_dispatch::valid_session_id;
use crate::core::{Core, WeakCore};
use crate::error::CoreError;
use crate::fsutil::atomic_write;
use crate::harness::Harness;
use crate::paths::HomeEnv;
use crate::protocol::{Empty, Event, SessionRef, methods};
use crate::registry::Registry;
use crate::workspace_store;

/// 하니스 삭제 명령의 시한(spec/03 7.6절).
pub const COMMAND_LIMIT: Duration = Duration::from_secs(60);
const POLL: Duration = Duration::from_millis(100);

// ─── 기록 ───

/// `trash/<sessionId>/delete.json`(spec/03 7.6절 4단계).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeleteRecord {
    /// 셸 세션은 `null`.
    pub harness: Option<Harness>,
    pub model_session_id: Option<String>,
    pub moves: Vec<Move>,
    /// 하니스 명령을 띄웠으면 그 프로세스.
    pub command: Option<CommandMark>,
    pub committed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Move {
    pub from: PathBuf,
    pub to: PathBuf,
}

/// 띄운 하니스 명령. 띄우기 직전에 `pid: null`로 쓰고, 띄운 뒤 pid와 커널이 기록한 그 프로세스의 시작 시각(epoch ms)으로
/// 다시 쓴다. 복구는 같은 pid의 시작 시각이 이 값과 같을 때만 '아직 도는 그 명령'으로 본다(pid 재사용을 가린다).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CommandMark {
    pub pid: Option<u32>,
    pub started_at: u64,
}

fn write_record(path: &Path, r: &DeleteRecord) -> Result<(), CoreError> {
    atomic_write(path, &serde_json::to_vec_pretty(r)?)?;
    Ok(())
}

// ─── core마다의 자리: 하니스 실행 파일 찾기, 시험 멈춤 지점 ───

/// 시험 전용: 삭제가 이 지점에 오면 정리 없이 손을 놓는다(core가 거기서 죽은 것처럼). 다시 띄운 core의 `recover`를 본다.
#[doc(hidden)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CrashPoint {
    /// `trash/<id>/`를 만들고 `delete.json`을 쓰기 전.
    BeforeRecord,
    /// `delete.json`을 쓰고 옮기기 전.
    AfterRecord,
    /// 첫 파일을 옮긴 뒤.
    AfterFirstMove,
    /// 다 옮기고 명령 전.
    AfterMoves,
    /// 명령을 띄워 pid를 적은 뒤(명령은 계속 돈다).
    CommandRunning,
    /// 명령이 끝나고 `committed` 전.
    AfterCommand,
    /// `committed`를 쓴 뒤.
    AfterCommit,
    /// 7단계: 서브 정리 뒤 기록을 지우기 전.
    AfterSubCleanup,
    /// 7단계: 기록을 지운 뒤 `trash/`를 지우기 전.
    AfterMetaDelete,
}

struct Slot {
    core: WeakCore,
    locator: Option<Arc<dyn HarnessLocator>>,
    crash: Option<CrashPoint>,
}

static SLOTS: LazyLock<Mutex<Vec<Slot>>> = LazyLock::new(Mutex::default);

fn with_slot<T>(core: &Core, f: impl FnOnce(&mut Slot) -> T) -> T {
    let mut slots = SLOTS.lock().expect("delete slots");
    slots.retain(|s| s.core.upgrade().is_some());
    let i = match slots
        .iter()
        .position(|s| s.core.upgrade().is_some_and(|c| Arc::ptr_eq(&c.0, &core.0)))
    {
        Some(i) => i,
        None => {
            slots.push(Slot {
                core: core.downgrade(),
                locator: None,
                crash: None,
            });
            slots.len() - 1
        }
    };
    f(&mut slots[i])
}

/// 하니스 실행 파일을 찾는 자리를 바꾼다(시험이 가짜 하니스 명령을 가리킬 때). 기본은 로그인 셸.
pub fn set_locator(core: &Core, locator: Arc<dyn HarnessLocator>) {
    with_slot(core, |s| s.locator = Some(locator));
}

#[doc(hidden)]
pub fn set_crash_point(core: &Core, point: Option<CrashPoint>) {
    with_slot(core, |s| s.crash = point);
}

fn locator(core: &Core) -> Arc<dyn HarnessLocator> {
    with_slot(core, |s| s.locator.clone()).unwrap_or_else(crate::adapter::default_locator)
}

/// 멈춤 지점이면 그 자리에서 손을 놓을 오류.
fn crash(core: &Core, at: CrashPoint) -> Result<(), CoreError> {
    if with_slot(core, |s| s.crash) == Some(at) {
        return Err(CoreError::failed(format!("시험 멈춤: {at:?}")));
    }
    Ok(())
}

// ─── 하니스 쪽 자리 ───

fn agy_dir(home: &HomeEnv) -> PathBuf {
    home.gemini_dir().join("antigravity-cli")
}

/// 파일로 지울 것(있는 것만). claude는 모든 프로젝트 폴더의 `<id>.jsonl`·`<id>/`와 `session-env/<id>/`, agy는
/// `brain/<id>/`·`annotations/<id>.pbtxt`·`implicit/<id>.pb`.
fn harness_files(home: &HomeEnv, harness: Harness, id: &str) -> Vec<PathBuf> {
    let mut out = vec![];
    match harness {
        Harness::Claude => {
            let claude = home.claude_dir();
            if let Ok(rd) = std::fs::read_dir(claude.join("projects")) {
                let mut dirs: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
                dirs.sort();
                for d in dirs {
                    out.push(d.join(format!("{id}.jsonl")));
                    out.push(d.join(id));
                }
            }
            out.push(claude.join("session-env").join(id));
        }
        Harness::Agy => {
            let agy = agy_dir(home);
            out.push(agy.join("brain").join(id));
            out.push(agy.join("annotations").join(format!("{id}.pbtxt")));
            out.push(agy.join("implicit").join(format!("{id}.pb")));
        }
        Harness::Codex => {}
    }
    out.retain(|p| std::fs::symlink_metadata(p).is_ok());
    out
}

/// 지울 경로가 그 하니스 폴더 안의 심링크 아닌 항목인가(spec/03 7.6절 2단계). 아니면 사유.
fn check_inside(root: &Path, p: &Path) -> Result<(), String> {
    let meta = std::fs::symlink_metadata(p).map_err(|e| format!("{}: {e}", p.display()))?;
    if meta.file_type().is_symlink() {
        return Err(format!("심링크다: {}", p.display()));
    }
    let root = std::fs::canonicalize(root).map_err(|e| format!("{}: {e}", root.display()))?;
    let parent = p
        .parent()
        .and_then(|d| std::fs::canonicalize(d).ok())
        .ok_or_else(|| format!("상위 폴더를 못 읽었다: {}", p.display()))?;
    if !parent.starts_with(&root) {
        return Err(format!("하니스 폴더 밖이다: {}", p.display()));
    }
    Ok(())
}

/// codex rollout 파일(`sessions/**/rollout-*-<id>.jsonl`, 옮겨 둔 `archived_sessions/` 포함)이 남았는가.
fn codex_rollout_exists(home: &HomeEnv, id: &str) -> bool {
    fn walk(dir: &Path, suffix: &str, depth: u8) -> bool {
        let Ok(rd) = std::fs::read_dir(dir) else {
            return false;
        };
        rd.flatten().any(|e| {
            let name = e.file_name();
            let name = name.to_string_lossy();
            match e.file_type() {
                Ok(t) if t.is_dir() => depth > 0 && walk(&e.path(), suffix, depth - 1),
                Ok(_) => name.starts_with("rollout-") && name.ends_with(suffix),
                Err(_) => false,
            }
        })
    }
    let suffix = format!("-{id}.jsonl");
    let codex = home.codex_dir();
    walk(&codex.join("sessions"), &suffix, 4) || walk(&codex.join("archived_sessions"), &suffix, 4)
}

/// 하니스 명령 뒤 그 대화가 하니스에 남았는가(codex는 rollout 파일, agy는 `conversations/<id>.db`).
fn conversation_remains(home: &HomeEnv, harness: Harness, id: &str) -> bool {
    match harness {
        Harness::Codex => codex_rollout_exists(home, id),
        Harness::Agy => agy_dir(home)
            .join("conversations")
            .join(format!("{id}.db"))
            .exists(),
        Harness::Claude => false,
    }
}

/// agy가 그 대화를 다른 곳에서 쓰고 있는가: `presence/<id>.lock`에 배타 잠금을 바로 잡지 못하면 참.
pub fn agy_presence_held(home: &HomeEnv, id: &str) -> bool {
    let Ok(f) = std::fs::File::open(agy_dir(home).join("presence").join(format!("{id}.lock")))
    else {
        return false;
    };
    // 잡았으면 파일을 닫을 때 풀린다.
    rustix::fs::flock(&f, rustix::fs::FlockOperation::NonBlockingLockExclusive).is_err()
}

fn busy_agy() -> CoreError {
    CoreError::busy("이 대화를 agy가 다른 곳에서 쓰고 있다")
}

// ─── 프로세스 ───

/// 커널이 기록한 그 프로세스의 시작 시각(epoch ms). 없거나 좀비면 `None`.
fn process_start_ms(pid: u32) -> Option<u64> {
    let pid = i32::try_from(pid).ok()?;
    // SAFETY: zeroed는 이 C 구조체의 유효한 값이고, 크기를 넘겨 커널이 그 안에만 쓴다.
    let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
    let size = std::mem::size_of::<libc::proc_bsdinfo>() as libc::c_int;
    // SAFETY: info는 size 바이트의 쓰기 가능한 버퍼다.
    let n =
        unsafe { libc::proc_pidinfo(pid, libc::PROC_PIDTBSDINFO, 0, (&raw mut info).cast(), size) };
    if n != size || info.pbi_status == libc::SZOMB {
        return None;
    }
    Some(info.pbi_start_tvsec * 1000 + info.pbi_start_tvusec / 1000)
}

fn now_ms() -> u64 {
    crate::sessions::list::now_ms()
}

/// 기록된 그 명령이 아직 돌면 끝날 때까지(최대 60초, 넘으면 SIGKILL) 기다린다.
async fn wait_recorded_command(mark: &CommandMark) {
    let Some(pid) = mark.pid else { return };
    let same = || process_start_ms(pid) == Some(mark.started_at);
    let deadline = tokio::time::Instant::now() + COMMAND_LIMIT;
    while same() {
        if tokio::time::Instant::now() >= deadline {
            tracing::warn!(
                pid,
                "남은 삭제 명령이 60초 안에 끝나지 않아 SIGKILL을 보낸다"
            );
            // SAFETY: 같은 시작 시각을 확인한 pid다.
            unsafe { libc::kill(pid as libc::pid_t, libc::SIGKILL) };
            for _ in 0..50 {
                if !same() {
                    break;
                }
                tokio::time::sleep(POLL).await;
            }
            return;
        }
        tokio::time::sleep(POLL).await;
    }
}

/// 하니스 삭제 명령을 띄우고 끝날 때까지 기다린다. 띄우기 직전·직후에 `delete.json`의 `command`를 쓴다.
/// 실패 사유(명령의 오류 글)는 `Ok(Err(..))`. 띄우지 못했으면 `Err`(아무것도 돌지 않았다).
async fn run_command(
    core: &Core,
    harness: Harness,
    id: &str,
    rec: &mut DeleteRecord,
    rec_path: &Path,
) -> Result<Option<String>, CoreError> {
    let loc = locator(core);
    let program = loc
        .resolve(harness)
        .await
        .ok_or_else(|| CoreError::failed(format!("{harness} 실행 파일을 찾지 못했다")))?;
    let args: Vec<&str> = match harness {
        Harness::Codex => vec!["delete", "--force", id],
        _ => vec!["conversations", "clean", "-y", id],
    };
    rec.command = Some(CommandMark {
        pid: None,
        started_at: now_ms(),
    });
    write_record(rec_path, rec)?;
    let mut child = tokio::process::Command::new(&program)
        .args(&args)
        .env_clear()
        .envs(loc.env().await)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        // core가 죽어도 명령은 끝까지 돈다(다시 뜬 core가 기다린다).
        .kill_on_drop(false)
        .spawn()
        .map_err(|e| CoreError::failed(format!("{} 을 띄우지 못했다: {e}", program.display())))?;
    if let Some(pid) = child.id() {
        rec.command = Some(CommandMark {
            pid: Some(pid),
            started_at: process_start_ms(pid).unwrap_or(0),
        });
        write_record(rec_path, rec)?;
    }
    crash(core, CrashPoint::CommandRunning)?;
    let mut stderr = child.stderr.take();
    let read = async {
        let mut buf = Vec::new();
        if let Some(s) = stderr.as_mut() {
            use tokio::io::AsyncReadExt;
            let _ = s.take(64 * 1024).read_to_end(&mut buf).await;
        }
        buf
    };
    let waited = tokio::time::timeout(COMMAND_LIMIT, async {
        let (status, err) = tokio::join!(child.wait(), read);
        (status, err)
    })
    .await;
    Ok(match waited {
        Ok((Ok(status), _)) if status.success() => None,
        Ok((Ok(status), err)) => Some({
            let t = String::from_utf8_lossy(&err).trim().to_owned();
            if t.is_empty() {
                format!("{harness} 삭제 명령 실패 ({status})")
            } else {
                t
            }
        }),
        Ok((Err(e), _)) => Some(format!("{harness} 삭제 명령을 기다리지 못했다: {e}")),
        Err(_) => {
            let _ = child.kill().await;
            Some(format!(
                "{harness} 삭제 명령이 {}초 안에 끝나지 않았다",
                COMMAND_LIMIT.as_secs()
            ))
        }
    })
}

// ─── 옮기기·되돌리기 ───

fn rename(from: &Path, to: &Path) -> Result<(), CoreError> {
    if let Some(d) = to.parent() {
        std::fs::create_dir_all(d)?;
    }
    std::fs::rename(from, to)
        .map_err(|e| CoreError::failed(format!("{}을 옮기지 못했다: {e}", from.display())))
}

/// `to`에 있고 `from`에 없는 것을 제자리로 돌린다(뒤에서부터).
fn restore(moves: &[Move]) -> Result<(), CoreError> {
    for m in moves.iter().rev() {
        if std::fs::symlink_metadata(&m.to).is_ok() && std::fs::symlink_metadata(&m.from).is_err() {
            rename(&m.to, &m.from)?;
        }
    }
    Ok(())
}

/// 되돌린 뒤 `trash/<id>/`를 지운다. 되돌리지 못하면 기록을 남긴다(다음에 뜰 때 다시 되돌린다).
fn restore_and_drop(trash: &Path, moves: &[Move]) -> Result<(), CoreError> {
    restore(moves)?;
    std::fs::remove_dir_all(trash)?;
    Ok(())
}

// ─── 삭제 ───

/// 세션이 든 워크스페이스.
fn locate(core: &Core, sid: &str) -> Option<String> {
    let p = core.paths();
    std::fs::read_dir(p.workspaces_dir())
        .ok()?
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|ws| !ws.starts_with('.') && workspace_store::exists(p, ws))
        .find(|ws| {
            workspace_store::list_sessions(p, ws)
                .is_ok_and(|l| l.iter().any(|m| m.session_id == sid))
        })
}

fn is_running(core: &Core, sid: &str) -> bool {
    core.running_sessions()
        .list()
        .iter()
        .any(|r| r.session_id == sid)
}

/// 세션 하나를 지운다(spec/03 7.6절 1~7단계).
pub async fn delete_session(core: &Core, sid: &str) -> Result<(), CoreError> {
    if !valid_session_id(sid) {
        return Err(CoreError::invalid(format!(
            "세션 id 형식이 아니다: {sid:?}"
        )));
    }
    let ws =
        locate(core, sid).ok_or_else(|| CoreError::not_found(format!("세션이 없다: {sid}")))?;
    let core2 = core.clone();
    let ws2 = ws.clone();
    core.queues()
        .session(sid)
        .run(|| async move { delete_in_lane(&core2, &ws2, sid).await })
        .await??;
    finish(core, Some(&ws), sid).await
}

/// 1~6단계. 세션 줄 안에서 부른다.
async fn delete_in_lane(core: &Core, ws: &str, sid: &str) -> Result<(), CoreError> {
    let p = core.paths();
    let home = core.home();
    let trash = p.trash_session_dir(sid);
    if trash.exists() {
        return Err(CoreError::busy("이 세션은 지우는 중이다"));
    }
    let meta = workspace_store::get_session(p, ws, sid)?;
    let harness = meta
        .model
        .filter(|_| meta.kind != Some(crate::types::SessionKind::Shell));
    let msid = meta.model_session_id.clone().filter(|_| harness.is_some());
    if let Some(id) = &msid
        && !valid_session_id(id)
    {
        return Err(CoreError::failed(format!(
            "하니스 세션 id 형식이 아니다: {id:?}"
        )));
    }
    let running = is_running(core, sid);
    let agy_id = msid.as_deref().filter(|_| harness == Some(Harness::Agy));

    // 1. 이 core가 돌리는 세션이면 잠금을 쥔 것이 우리 agy라 3단계 뒤에 본다.
    if let Some(id) = agy_id
        && !running
        && agy_presence_held(home, id)
    {
        return Err(busy_agy());
    }

    // 2. 지울 파일을 모아 검사한다.
    let files = match (harness, &msid) {
        (Some(h), Some(id)) => harness_files(home, h, id),
        _ => vec![],
    };
    if let Some(h) = harness {
        let root = h.global_dir(home);
        for f in &files {
            check_inside(&root, f).map_err(|why| {
                CoreError::failed(format!("하니스 대화 파일을 지울 수 없다 — {why}"))
            })?;
        }
    }

    // 3. 돌고 있으면 끝낸다.
    if running {
        core.session_lifecycle()
            .close_in_lane(core.clone(), sid.to_owned())
            .await?;
        if let Some(id) = agy_id
            && agy_presence_held(home, id)
        {
            return Err(busy_agy());
        }
    }

    // 4. 기록을 먼저 쓰고 옮긴다.
    std::fs::create_dir_all(&trash)?;
    crash(core, CrashPoint::BeforeRecord)?;
    let moves: Vec<Move> = files
        .iter()
        .enumerate()
        .map(|(i, f)| Move {
            from: f.clone(),
            to: trash.join("files").join(format!(
                "{i}-{}",
                f.file_name()
                    .map(|n| n.to_string_lossy())
                    .unwrap_or_default()
            )),
        })
        .collect();
    let rec_path = p.trash_delete_json(sid);
    let mut rec = DeleteRecord {
        harness,
        model_session_id: msid.clone(),
        moves: moves.clone(),
        command: None,
        committed: false,
    };
    if let Err(e) = write_record(&rec_path, &rec) {
        let _ = std::fs::remove_dir_all(&trash);
        return Err(e);
    }
    crash(core, CrashPoint::AfterRecord)?;
    for (i, m) in moves.iter().enumerate() {
        if let Err(e) = rename(&m.from, &m.to) {
            restore_and_drop(&trash, &moves[..i])?;
            return Err(e);
        }
        if i == 0 {
            crash(core, CrashPoint::AfterFirstMove)?;
        }
    }
    crash(core, CrashPoint::AfterMoves)?;

    // 5. 하니스 명령(codex·agy). 끝나면 종료 코드와 관계없이 대화가 남았는지로 본다.
    if let (Some(h @ (Harness::Codex | Harness::Agy)), Some(id)) = (harness, &msid) {
        let failure = match run_command(core, h, id, &mut rec, &rec_path).await {
            Ok(f) => f,
            Err(e) if rec.command.is_some_and(|c| c.pid.is_some()) => return Err(e),
            Err(e) => {
                restore_and_drop(&trash, &moves)?;
                return Err(e);
            }
        };
        if conversation_remains(home, h, id) {
            restore_and_drop(&trash, &moves)?;
            return Err(CoreError::failed(failure.unwrap_or_else(|| {
                format!("{h} 삭제 명령 뒤에도 대화가 남아 있다")
            })));
        }
        crash(core, CrashPoint::AfterCommand)?;
    }

    // 6. 여기부터는 되돌리지 않는다.
    rec.committed = true;
    write_record(&rec_path, &rec)?;
    crash(core, CrashPoint::AfterCommit)
}

/// 7단계: 서브 정리 → 세션 폴더·기록 삭제 → `trash/<id>/` 삭제 → `session.removed`·`sessions.changed`. 기록을 지우지 못하면
/// `trash/`를 남겨 다음에 뜰 때 다시 한다.
async fn finish(core: &Core, ws: Option<&str>, sid: &str) -> Result<(), CoreError> {
    if let Some(ws) = ws
        && let Ok(meta) = workspace_store::get_session(core.paths(), ws, sid)
    {
        let ops = core.subagent_ops();
        let subs = if meta.parent_session_id.is_some() && meta.agent_name.is_some() {
            if meta.cleaned_at.is_some() {
                vec![]
            } else {
                vec![sid.to_owned()]
            }
        } else {
            ops.subs_of(core.clone(), ws.to_owned(), sid.to_owned())
                .await
                .unwrap_or_else(|e| {
                    tracing::warn!(sid, "삭제: 서브 목록을 못 읽었다: {e}");
                    vec![]
                })
        };
        for s in subs {
            if let Err(e) = ops.cleanup(core.clone(), ws.to_owned(), s.clone()).await {
                tracing::warn!(sid, sub = s, "삭제: 서브 정리 실패(계속한다): {e}");
            }
        }
        crash(core, CrashPoint::AfterSubCleanup)?;
        workspace_store::delete_session(core, ws, sid).await?;
        crash(core, CrashPoint::AfterMetaDelete)?;
    }
    match std::fs::remove_dir_all(core.paths().trash_session_dir(sid)) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
        _ => {}
    }
    core.emit_all(Event::SessionRemoved(SessionRef {
        session_id: sid.to_owned(),
    }));
    if let Some(ws) = ws {
        core.session_meta_changed(ws);
    }
    Ok(())
}

// ─── 뜰 때 복구 ───

/// 소켓을 열기 전에 `trash/` 아래 남은 삭제를 `delete.json`으로 판정해 마무리하거나 되돌린다(spec/03 7.6절). 하나라도
/// 실패하면 첫 실패를 돌려준다(core는 읽기 전용으로 뜬다). 두 번 돌려도 결과가 같다.
pub async fn recover(core: &Core) -> Result<(), CoreError> {
    let Ok(rd) = std::fs::read_dir(core.paths().trash_dir()) else {
        return Ok(());
    };
    let mut names: Vec<String> = rd
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    let mut first = None;
    for sid in names {
        if !valid_session_id(&sid) {
            tracing::warn!(sid, "삭제 복구: 세션 id가 아닌 폴더라 건너뛴다");
            continue;
        }
        if let Err(e) = recover_one(core, &sid).await {
            tracing::error!(sid, "삭제 복구 실패: {e}");
            first.get_or_insert(CoreError::new(
                e.kind,
                format!("세션 {sid} 삭제 복구 — {}", e.message),
            ));
        }
    }
    first.map_or(Ok(()), Err)
}

async fn recover_one(core: &Core, sid: &str) -> Result<(), CoreError> {
    let trash = core.paths().trash_session_dir(sid);
    let raw = match std::fs::read(core.paths().trash_delete_json(sid)) {
        Ok(b) => b,
        // 기록을 쓰다 죽었다: 아무것도 옮기지 않았다.
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            std::fs::remove_dir_all(&trash)?;
            return Ok(());
        }
        Err(e) => return Err(e.into()),
    };
    let rec: DeleteRecord = serde_json::from_slice(&raw)
        .map_err(|e| CoreError::failed(format!("delete.json을 읽지 못했다: {e}")))?;
    let mut committed = rec.committed;
    if !committed && let Some(cmd) = &rec.command {
        wait_recorded_command(cmd).await;
        if let (Some(h), Some(id)) = (rec.harness, &rec.model_session_id)
            && valid_session_id(id)
            && !conversation_remains(core.home(), h, id)
        {
            let mut r = rec.clone();
            r.committed = true;
            write_record(&core.paths().trash_delete_json(sid), &r)?;
            committed = true;
        }
    }
    if committed {
        return finish(core, locate(core, sid).as_deref(), sid).await;
    }
    restore_and_drop(&trash, &rec.moves)
}

pub fn register(r: &mut Registry) {
    r.handle::<methods::SessionDelete, _, _>(|ctx, p| async move {
        delete_session(&ctx.core, &p.session_id).await?;
        Ok(Empty {})
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    // 잡는 결함: 지울 파일 검사가 심링크나 하니스 폴더 밖(심링크로 이어진 프로젝트 폴더)을 통과시켜 남의 파일을 옮긴다.
    // 기대값 출처: spec/03 7.6절 2단계.
    #[test]
    fn inside_check_refuses_symlink_and_outside() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path().join(".claude");
        let outside = d.path().join("elsewhere");
        std::fs::create_dir_all(root.join("projects/p")).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(root.join("projects/p/a.jsonl"), "x").unwrap();
        std::fs::write(outside.join("a.jsonl"), "x").unwrap();
        check_inside(&root, &root.join("projects/p/a.jsonl")).unwrap();
        std::os::unix::fs::symlink(outside.join("a.jsonl"), root.join("projects/p/b.jsonl"))
            .unwrap();
        assert!(
            check_inside(&root, &root.join("projects/p/b.jsonl"))
                .unwrap_err()
                .contains("심링크")
        );
        std::os::unix::fs::symlink(&outside, root.join("projects/q")).unwrap();
        assert!(
            check_inside(&root, &root.join("projects/q/a.jsonl"))
                .unwrap_err()
                .contains("밖")
        );
    }
}
