//! 세션 삭제(`session.delete`)와 하니스 쪽 대화 데이터 삭제, 뜰 때 복구(spec/03 3.4·7.6절, spec/02 2.1절).
//!
//! 주인: B4-1.
//!
//! 삭제는 전부 되거나 전부 안 된다. 되돌릴 수 없는 단계는 하니스 명령(codex `delete`, agy `conversations clean`) 하나라, 그
//! 앞은 실패하면 되돌리고 그 뒤(`committed`)는 실패해도 끝까지 마친다. 진행은 `trash/<sessionId>/delete.json`에 먼저 적고
//! 움직이므로, core가 어디서 죽어도 다음에 뜰 때 소켓을 열기 전에 `recover`가 그 기록으로 마무리하거나 되돌린다.
//!
//! 줄: 1~6단계는 그 세션 줄 하나만 쥔다(세션을 끝내는 것은 `close_in_lane`). 끝낸 뒤 지울 목록을 확정하기 전에 그
//! 세션의 처리 중인 훅을 기다리고 새 훅을 막는다(`capture::hold_for_delete`, 7단계까지 쥔다). 세션 줄을 놓은 뒤
//! 7단계에서 서브를 하나씩 `SubagentOps::cleanup`으로 정리하고(서브마다 자기 세션 줄), 워크스페이스 줄에서 기록을
//! 지운다. 삭제가 끝날 때까지
//! `trash/<sessionId>/`가 있으므로 그 사이 `session.open`은 `not-found`, 다른 `session.delete`는 `busy`다.
//!
//! agy의 '다른 곳에서 쓰는 중' 검사는 `presence/<id>.lock`에 배타 잠금(`flock`)을 바로 잡아 보는 것이다. 실제 agy가 이
//! 방식으로 잠그는지는 재지 않았다(메인 List B). 이 core가 그 세션을 돌리고 있으면 잠금을 쥔 것이 우리 agy 자신이므로
//! 3단계에서 끝낸 뒤에 본다.

use std::io::ErrorKind as IoKind;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::adapter::HarnessLocator;
use crate::chat_server::{ChatServer, ServerKey};
use crate::cli_dispatch::valid_session_id;
use crate::core::{Core, WeakCore};
use crate::error::{CoreError, ErrorKind};
use crate::fsutil::atomic_write;
use crate::harness::Harness;
use crate::paths::HomeEnv;
use crate::protocol::{Event, SessionDeleteResult, SessionRef, SubReceipt, methods};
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
    /// claude가 `/clear`로 넘어가기 전 id들. 그 파일도 `moves`에 든다.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub prior_model_session_ids: Vec<String>,
    /// hermes 대화가 있는 Hermes 홈.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hermes_home: Option<PathBuf>,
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
    /// 명령을 띄웠고 pid를 적기 전(명령은 계속 돈다).
    CommandSpawned,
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

fn unreadable(p: &Path, e: std::io::Error) -> CoreError {
    CoreError::failed(format!("{}을 읽지 못했다: {e}", p.display()))
}

/// 그 자리에 무언가 있는가. 없음(`NotFound`, 중간이 폴더가 아님)만 거짓이고, 그 밖에 읽지 못한 것은 오류다 — 못 읽은 것을
/// '없음'으로 여기면 한쪽만 지워진다.
fn present(p: &Path) -> Result<bool, CoreError> {
    match std::fs::symlink_metadata(p) {
        Ok(_) => Ok(true),
        Err(e) if matches!(e.kind(), IoKind::NotFound | IoKind::NotADirectory) => Ok(false),
        Err(e) => Err(unreadable(p, e)),
    }
}

/// 폴더의 항목들. 폴더가 없으면 빈 목록, 못 읽으면 오류.
fn entries(dir: &Path) -> Result<Vec<std::fs::DirEntry>, CoreError> {
    let rd = match std::fs::read_dir(dir) {
        Ok(rd) => rd,
        Err(e) if e.kind() == IoKind::NotFound => return Ok(vec![]),
        Err(e) => return Err(unreadable(dir, e)),
    };
    rd.map(|e| e.map_err(|e| unreadable(dir, e))).collect()
}

/// 파일로 지울 것(있는 것만). claude는 모든 프로젝트 폴더의 `<id>.jsonl`·`<id>/`와 `session-env/<id>/`, agy는
/// `brain/<id>/`·`annotations/<id>.pbtxt`·`implicit/<id>.pb`. agy 대화 파일(`conversations/<id>.db`, 옛 형식 `.pb`)은
/// 옮기지 않는다 — `conversations clean`이 그것으로 대화를 찾아 요약 행·색인·presence와 함께 지운다. 하니스 폴더를 못 읽으면
/// 오류다. 있는 항목이 기대한 유형(폴더 자리는 폴더, 파일 자리는 일반 파일)이 아니면 오류다 — 파일 자리의 폴더를 통째로
/// 지우지 않는다. 심링크는 여기서 거르지 않고 2단계 검사가 거절한다.
fn harness_files(home: &HomeEnv, harness: Harness, id: &str) -> Result<Vec<PathBuf>, CoreError> {
    // (자리, 폴더 자리인가)
    let mut out: Vec<(PathBuf, bool)> = vec![];
    match harness {
        Harness::Claude => {
            let claude = home.claude_dir();
            let mut dirs = vec![];
            for e in entries(&claude.join("projects"))? {
                let t = e.file_type().map_err(|x| unreadable(&e.path(), x))?;
                // 프로젝트 폴더. 심링크도 넣는다 — 2단계 검사가 하니스 폴더 밖이면 거절한다.
                if t.is_dir() || t.is_symlink() {
                    dirs.push(e.path());
                }
            }
            dirs.sort();
            for d in dirs {
                out.push((d.join(format!("{id}.jsonl")), false));
                out.push((d.join(id), true));
            }
            out.push((claude.join("session-env").join(id), true));
        }
        Harness::Agy => {
            let agy = agy_dir(home);
            out.push((agy.join("brain").join(id), true));
            out.push((agy.join("annotations").join(format!("{id}.pbtxt")), false));
            out.push((agy.join("implicit").join(format!("{id}.pb")), false));
        }
        Harness::Codex | Harness::Opencode | Harness::Hermes => {}
    }
    let mut found = vec![];
    for (p, want_dir) in out {
        let t = match std::fs::symlink_metadata(&p) {
            Ok(m) => m.file_type(),
            Err(e) if e.kind() == IoKind::NotFound => continue,
            Err(e) => return Err(unreadable(&p, e)),
        };
        if !t.is_symlink() && (if want_dir { !t.is_dir() } else { !t.is_file() }) {
            return Err(CoreError::failed(format!(
                "하니스 대화 파일을 지울 수 없다 — {}이 아닌 항목이다: {}",
                if want_dir { "폴더" } else { "일반 파일" },
                p.display()
            ))
            .with_text("session.delete-failed", []));
        }
        found.push(p);
    }
    Ok(found)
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

/// codex rollout 파일(`sessions/**/rollout-*-<id>.jsonl`, 옮겨 둔 `archived_sessions/` 포함)이 남았는가. 못 읽으면 오류.
fn codex_rollout_exists(home: &HomeEnv, id: &str) -> Result<bool, CoreError> {
    fn walk(dir: &Path, suffix: &str, depth: u8) -> Result<bool, CoreError> {
        for e in entries(dir)? {
            let t = e.file_type().map_err(|x| unreadable(&e.path(), x))?;
            if t.is_dir() {
                if depth > 0 && walk(&e.path(), suffix, depth - 1)? {
                    return Ok(true);
                }
                continue;
            }
            let name = e.file_name();
            let name = name.to_string_lossy();
            if name.starts_with("rollout-") && name.ends_with(suffix) {
                return Ok(true);
            }
        }
        Ok(false)
    }
    let suffix = format!("-{id}.jsonl");
    let codex = home.codex_dir();
    Ok(walk(&codex.join("sessions"), &suffix, 4)?
        || walk(&codex.join("archived_sessions"), &suffix, 4)?)
}

/// 하니스 명령 뒤 그 대화가 하니스에 남았는가(codex는 rollout 파일, agy는 `conversations/<id>.db`와 옛 형식
/// `conversations/<id>.pb`). 못 읽으면 오류.
fn conversation_remains(home: &HomeEnv, harness: Harness, id: &str) -> Result<bool, CoreError> {
    match harness {
        Harness::Codex => codex_rollout_exists(home, id),
        Harness::Agy => {
            let dir = agy_dir(home).join("conversations");
            Ok(present(&dir.join(format!("{id}.db")))? || present(&dir.join(format!("{id}.pb")))?)
        }
        Harness::Claude => Ok(false),
        Harness::Opencode | Harness::Hermes => unreachable!("서버에 묻는다"),
    }
}

/// 다른 Ergane 세션이 지금 쓰는 이 서버의 대화들. 탭 둘이 `/sessions`나 `/resume`으로 같은 대화를 열 수 있다. 못 읽은 워크스페이스가
/// 있으면 오류다.
fn chats_in_use(core: &Core, harness: Harness, except: &str) -> Result<Vec<String>, CoreError> {
    let p = core.paths();
    let mut out = vec![];
    for e in entries(&p.workspaces_dir())? {
        let ws = e.file_name().to_string_lossy().into_owned();
        if ws.starts_with('.') || !workspace_store::exists(p, &ws) {
            continue;
        }
        let sessions = workspace_store::list_sessions(p, &ws)?;
        out.extend(
            sessions
                .into_iter()
                .filter(|m| m.model == Some(harness) && m.session_id != except)
                .filter_map(|m| m.model_session_id),
        );
    }
    Ok(out)
}

/// 넘어가기 전 대화들을 지운다. 지우지 못한 것은 로그에만 남긴다.
async fn delete_prior(server: &mut ChatServer, prior: &[String]) {
    for id in prior {
        if let Err(e) = server.delete(id).await
            && e.kind != ErrorKind::NotFound
        {
            tracing::warn!("앞 대화를 지우지 못했다({id}): {e}");
        }
    }
}

/// agy가 그 대화를 다른 곳에서 쓰고 있는가: `presence/<id>.lock`에 배타 잠금을 바로 잡지 못하면 참. 잠금 파일이 없으면
/// 거짓, 열거나 잠가 보지 못하면 오류.
pub fn agy_presence_held(home: &HomeEnv, id: &str) -> Result<bool, CoreError> {
    let path = agy_dir(home).join("presence").join(format!("{id}.lock"));
    let f = match std::fs::File::open(&path) {
        Ok(f) => f,
        Err(e) if e.kind() == IoKind::NotFound => return Ok(false),
        Err(e) => return Err(unreadable(&path, e)),
    };
    // 잡았으면 파일을 닫을 때 풀린다.
    match rustix::fs::flock(&f, rustix::fs::FlockOperation::NonBlockingLockExclusive) {
        Ok(()) => Ok(false),
        Err(e) if e == rustix::io::Errno::WOULDBLOCK => Ok(true),
        Err(e) => Err(CoreError::failed(format!(
            "{}을 잠가 보지 못했다: {e}",
            path.display()
        ))),
    }
}

/// 하니스 명령에 넘길 대화 id인가: 경로 조각으로 안전하고 옵션으로 읽히지 않는다(하이픈으로 시작하지 않는다). claude id는
/// 모든 프로젝트 폴더에서 같은 이름 항목을 모으는 데 쓰이므로 UUID만 받는다(claude 세션 id의 형식).
fn valid_harness_id(harness: Harness, id: &str) -> bool {
    match harness {
        Harness::Claude => workspace_store::is_uuid(id),
        _ => valid_session_id(id) && !id.starts_with('-'),
    }
}

fn busy_agy() -> CoreError {
    CoreError::busy("이 대화를 agy가 다른 곳에서 쓰고 있다").with_text("session.in-use", [])
}

// ─── 프로세스 ───

/// 커널이 기록한 그 프로세스의 시작 시각(epoch ms). 없거나 좀비면 `None`.
pub(crate) fn process_start_ms(pid: u32) -> Option<u64> {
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

/// 기록된 그 명령이 아직 돌면 끝날 때까지(최대 60초, 넘으면 SIGKILL) 기다린다. pid를 적기 전에 죽었으면(시작함만 있음)
/// 그 명령이 시한을 다 쓸 때까지, 곧 시작 시각부터 60초가 지날 때까지 기다린다.
async fn wait_recorded_command(mark: &CommandMark) {
    let limit_ms = COMMAND_LIMIT.as_millis() as u64;
    let Some(pid) = mark.pid else {
        let left = mark
            .started_at
            .saturating_add(limit_ms)
            .saturating_sub(now_ms())
            .min(limit_ms);
        tracing::info!(
            left_ms = left,
            "pid를 적기 전에 멈춘 삭제 명령이 시한을 다 쓰기를 기다린다"
        );
        tokio::time::sleep(Duration::from_millis(left)).await;
        return;
    };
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

/// 하니스 명령의 결과.
enum Ran {
    /// 아무것도 띄우지 않았다(되돌려도 된다).
    NotStarted(CoreError),
    /// 띄운 것이 돌고 있을 수 있는데 끝까지 보지 못했다(기록 실패·시험 멈춤). 되돌리지 않고 다음에 뜰 때 판정한다.
    Abandoned(CoreError),
    /// 끝났다. 실패했으면 그 사유(명령의 오류 글).
    Finished(Option<String>),
}

/// 하니스 삭제 명령에 넘기지 않는 세션 신원 변수.
const SESSION_IDENTITY_VARS: [&str; 5] = [
    "ERGANE_WS_DIR",
    "ERGANE_WS_SESSION",
    "ERGANE_CLI",
    "CODEX_THREAD_ID",
    "ANTIGRAVITY_CONVERSATION_ID",
];

/// 표준 오류에서 남기는 양. 그 뒤도 끝까지 읽어 비운다(파이프가 차서 명령이 멈추지 않게).
const STDERR_KEEP: usize = 64 * 1024;

/// 하니스 삭제 명령을 띄우고 끝날 때까지 기다린다. 띄우기 전에 `delete.json`의 `command`에 시작함과 시각(`pid: null`)을,
/// 띄운 뒤 pid와 그 프로세스의 시작 시각을 쓴다.
async fn run_command(
    core: &Core,
    harness: Harness,
    id: &str,
    rec: &mut DeleteRecord,
    rec_path: &Path,
) -> Ran {
    let loc = locator(core);
    let Some(program) = loc.resolve(harness).await else {
        return Ran::NotStarted(
            CoreError::failed(format!("{harness} 실행 파일을 찾지 못했다"))
                .with_text("cli.not-found", [("harness", harness.to_string())]),
        );
    };
    let args: Vec<&str> = match harness {
        Harness::Codex => vec!["delete", "--force", id],
        _ => vec!["conversations", "clean", "-y", id],
    };
    rec.command = Some(CommandMark {
        pid: None,
        started_at: now_ms(),
    });
    if let Err(e) = write_record(rec_path, rec) {
        return Ran::NotStarted(e);
    }
    let mut cmd = tokio::process::Command::new(&program);
    cmd.args(&args).env_clear().envs(loc.env().await);
    // 세션 신원 변수는 넘기지 않는다(core가 세션 안에서 떴으면 로그인 셸 환경에 실려 온다). R2a의 env_probe 헤드리스 목록
    // (HEADLESS_DROP)과 같은 다섯이다 — 머지 뒤 그 함수로 합칠 수 있다.
    for k in SESSION_IDENTITY_VARS {
        cmd.env_remove(k);
    }
    let spawned = cmd
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        // core가 죽어도 명령은 끝까지 돈다(다시 뜬 core가 기다린다).
        .kill_on_drop(false)
        .spawn();
    let mut child = match spawned {
        Ok(c) => c,
        Err(e) => {
            return Ran::NotStarted(CoreError::failed(format!(
                "{} 을 띄우지 못했다: {e}",
                program.display()
            )));
        }
    };
    if let Err(e) = crash(core, CrashPoint::CommandSpawned) {
        return Ran::Abandoned(e);
    }
    if let Some(pid) = child.id() {
        rec.command = Some(CommandMark {
            pid: Some(pid),
            started_at: process_start_ms(pid).unwrap_or(0),
        });
        if let Err(e) = write_record(rec_path, rec) {
            return Ran::Abandoned(e);
        }
    }
    if let Err(e) = crash(core, CrashPoint::CommandRunning) {
        return Ran::Abandoned(e);
    }
    let mut stderr = child.stderr.take();
    let read = async {
        let mut kept = Vec::new();
        if let Some(s) = stderr.as_mut() {
            use tokio::io::AsyncReadExt;
            let mut buf = [0u8; 8192];
            while let Ok(n) = s.read(&mut buf).await {
                if n == 0 {
                    break;
                }
                let room = STDERR_KEEP.saturating_sub(kept.len());
                kept.extend_from_slice(&buf[..n.min(room)]);
            }
        }
        kept
    };
    let waited = tokio::time::timeout(COMMAND_LIMIT, async {
        let (status, err) = tokio::join!(child.wait(), read);
        (status, err)
    })
    .await;
    Ran::Finished(match waited {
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

/// `to`에 있고 `from`에 없는 것을 제자리로 돌린다(뒤에서부터). 제자리에 이미 무언가 있거나 어느 쪽이든 읽지 못하면
/// 멈추고 오류다(옮겨 둔 것과 기록을 남긴다).
fn restore(moves: &[Move]) -> Result<(), CoreError> {
    for m in moves.iter().rev() {
        match (present(&m.to)?, present(&m.from)?) {
            (true, false) => rename(&m.to, &m.from)?,
            (true, true) => {
                return Err(CoreError::failed(format!(
                    "되돌릴 자리에 이미 무언가 있다: {} (옮겨 둔 것은 {}에 남겼다)",
                    m.from.display(),
                    m.to.display()
                )));
            }
            _ => {}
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

/// 경로가 절대 경로이고 `.`·`..` 조각이 없는가.
fn plain_absolute(p: &Path) -> bool {
    p.is_absolute()
        && p.components()
            .all(|c| matches!(c, Component::RootDir | Component::Normal(_)))
}

/// 그 하니스·대화에서 파일로 지울 수 있는 자리(4단계 목록과 같은 모양). claude의 프로젝트 폴더는 `projects/` 바로 아래 아무
/// 폴더다.
fn allowed_from(home: &HomeEnv, harness: Harness, id: &str, from: &Path) -> bool {
    match harness {
        Harness::Claude => {
            let claude = home.claude_dir();
            from == claude.join("session-env").join(id)
                || from.parent().and_then(Path::parent) == Some(claude.join("projects").as_path())
                    && from
                        .file_name()
                        .is_some_and(|n| n == id || *n == *format!("{id}.jsonl"))
        }
        Harness::Agy => {
            let agy = agy_dir(home);
            [
                agy.join("brain").join(id),
                agy.join("annotations").join(format!("{id}.pbtxt")),
                agy.join("implicit").join(format!("{id}.pb")),
            ]
            .iter()
            .any(|p| p == from)
        }
        Harness::Codex | Harness::Opencode | Harness::Hermes => false,
    }
}

/// 복구가 읽은 `moves`가 그 세션의 `trash/<id>/files/` 아래와 그 하니스·대화의 지울 수 있는 자리 사이인가(기록이 틀리거나
/// 망가져도 밖의 파일을 옮기지 않게).
fn check_moves(core: &Core, sid: &str, rec: &DeleteRecord) -> Result<(), CoreError> {
    if rec.moves.is_empty() {
        return Ok(());
    }
    let (Some(h), Some(id)) = (rec.harness, rec.model_session_id.as_deref()) else {
        return Err(CoreError::failed(
            "delete.json에 하니스나 대화 id 없이 옮긴 기록이 있다",
        ));
    };
    let ids: Vec<&str> = std::iter::once(id)
        .chain(rec.prior_model_session_ids.iter().map(String::as_str))
        .collect();
    let files = core.paths().trash_session_dir(sid).join("files");
    for m in &rec.moves {
        let to_ok = plain_absolute(&m.to) && m.to.parent() == Some(files.as_path());
        let from_ok = plain_absolute(&m.from)
            && ids
                .iter()
                .any(|id| allowed_from(core.home(), h, id, &m.from));
        if !to_ok || !from_ok {
            return Err(CoreError::failed(format!(
                "delete.json의 옮김이 허용된 자리 밖이다: {} → {}",
                m.from.display(),
                m.to.display()
            )));
        }
    }
    Ok(())
}

// ─── 삭제 ───

/// 세션이 든 워크스페이스. 다 읽고도 없으면 `None`, 못 읽은 워크스페이스가 있어 가리지 못하면 오류.
fn locate(core: &Core, sid: &str) -> Result<Option<String>, CoreError> {
    let p = core.paths();
    let mut unread = None;
    for e in entries(&p.workspaces_dir())? {
        let ws = e.file_name().to_string_lossy().into_owned();
        if ws.starts_with('.') || !workspace_store::exists(p, &ws) {
            continue;
        }
        match workspace_store::list_sessions(p, &ws) {
            Ok(l) if l.iter().any(|m| m.session_id == sid) => return Ok(Some(ws)),
            Ok(_) => {}
            Err(e) => {
                unread.get_or_insert(e);
            }
        }
    }
    match unread {
        Some(e) => Err(CoreError::failed(format!(
            "세션이 든 워크스페이스를 가리지 못했다 — {}",
            e.message
        ))),
        None => Ok(None),
    }
}

fn is_running(core: &Core, sid: &str) -> bool {
    core.running_sessions()
        .list()
        .iter()
        .any(|r| r.session_id == sid)
}

/// 세션 하나를 지운다(spec/03 7.6절 1~7단계).
pub async fn delete_session(core: &Core, sid: &str) -> Result<SessionDeleteResult, CoreError> {
    if !valid_session_id(sid) {
        return Err(CoreError::invalid(format!(
            "세션 id 형식이 아니다: {sid:?}"
        )));
    }
    let ws = locate(core, sid)?.ok_or_else(|| {
        CoreError::not_found(format!("세션이 없다: {sid}")).with_text("session.not-found", [])
    })?;
    let core2 = core.clone();
    let ws2 = ws.clone();
    // 훅을 막은 채(`hold`) 7단계까지 간다. 기록을 지우는 동안 늦은 훅이 지울 세션의 기록을 고치지 않게.
    let hold = core
        .queues()
        .session(sid)
        .run(|| async move { delete_in_lane(&core2, &ws2, sid).await })
        .await??;
    let receipts = finish(core, Some(&ws), sid).await;
    drop(hold);
    Ok(SessionDeleteResult {
        receipts: receipts?,
    })
}

/// 지울 하니스 쪽 대화(셸 세션은 비었다).
#[derive(Debug, Clone, Default)]
struct Target {
    harness: Option<Harness>,
    /// 하니스 세션 id. claude 세션의 `modelSessionId`가 null이면(옛 기록) `sessionId`다(spec/03 7.6절 2단계 — 옛 TS는
    /// claude 세션도 null로 적었다).
    msid: Option<String>,
    /// claude가 `/clear`로, opencode와 hermes가 `/new`·`/sessions`·`/resume`으로 넘어가기 전 id들. 함께 지운다.
    prior: Vec<String>,
}

fn harness_target(meta: &crate::types::SessionMeta, sid: &str) -> Result<Target, CoreError> {
    let harness = meta
        .model
        .filter(|_| meta.kind != Some(crate::types::SessionKind::Shell));
    let (msid, prior) = match harness {
        None => (None, vec![]),
        Some(Harness::Claude) => (
            Some(
                meta.model_session_id
                    .clone()
                    .unwrap_or_else(|| sid.to_owned()),
            ),
            meta.prior_model_session_ids.clone().unwrap_or_default(),
        ),
        Some(h) if h.uses_server() => (
            meta.model_session_id.clone(),
            meta.prior_model_session_ids.clone().unwrap_or_default(),
        ),
        Some(_) => (meta.model_session_id.clone(), vec![]),
    };
    if let Some(h) = harness {
        for id in msid.iter().chain(&prior) {
            if !valid_harness_id(h, id) {
                return Err(CoreError::failed(format!(
                    "하니스 세션 id 형식이 아니다: {id:?}"
                )));
            }
        }
    }
    Ok(Target {
        harness,
        msid,
        prior,
    })
}

/// 2단계: 지울 파일을 모아 검사한다(넘어가기 전 id들의 파일 포함).
fn checked_files(home: &HomeEnv, t: &Target) -> Result<Vec<PathBuf>, CoreError> {
    let (Some(h), Some(id)) = (t.harness, t.msid.as_deref()) else {
        return Ok(vec![]);
    };
    let mut files: Vec<PathBuf> = vec![];
    for id in t.prior.iter().map(String::as_str).chain([id]) {
        for f in harness_files(home, h, id)? {
            if !files.contains(&f) {
                files.push(f);
            }
        }
    }
    let root = h.global_dir(home);
    for f in &files {
        check_inside(&root, f).map_err(|why| {
            CoreError::failed(format!("하니스 대화 파일을 지울 수 없다 — {why}"))
                .with_text("session.delete-failed", [])
        })?;
    }
    Ok(files)
}

/// 1~6단계. 세션 줄 안에서 부른다. 돌려준 `DeleteHold`를 쥔 동안 그 세션의 훅은 받지 않는다.
async fn delete_in_lane(
    core: &Core,
    ws: &str,
    sid: &str,
) -> Result<crate::capture::DeleteHold, CoreError> {
    let p = core.paths();
    let home = core.home();
    let trash = p.trash_session_dir(sid);
    if trash.exists() {
        return Err(CoreError::busy("이 세션은 지우는 중이다").with_text("session.deleting", []));
    }
    let running = is_running(core, sid);
    let agy_id =
        |h: Option<Harness>, id: &Option<String>| id.clone().filter(|_| h == Some(Harness::Agy));

    // 2. 돌고 있으면 끝내기 전에 한 번 모아 검사한다(지울 수 없는 세션을 끝내지 않는다). 3. 그다음 끝낸다.
    if running {
        checked_files(
            home,
            &harness_target(&workspace_store::get_session(p, ws, sid)?, sid)?,
        )?;
        crate::subagents::close_tabs(core, sid);
        core.session_lifecycle()
            .close_in_lane(core.clone(), sid.to_owned())
            .await?;
    }
    // 이미 받은 훅이 하니스 세션 id(claude `/clear`의 새 id, codex·agy 캡처)를 기록할 때까지 기다리고 새 훅을 막은 뒤
    // 목록을 확정한다 — 끝나며 하니스가 새로 쓴 파일(claude `<id>/`, agy annotations·implicit)과 그 사이 확정된 id까지.
    let hold = crate::capture::hold_for_delete(core, sid).await?;
    let meta = workspace_store::get_session(p, ws, sid)?;
    let server_key = ServerKey::of(&meta);
    let mut target = harness_target(&meta, sid)?;
    if let Some(key) = &server_key {
        let in_use = chats_in_use(core, key.harness, sid)?;
        target.msid = target.msid.filter(|id| !in_use.contains(id));
        target.prior.retain(|id| !in_use.contains(id));
    }

    // 1. 이 core가 돌리던 세션이면 잠금을 쥔 것이 우리 agy라 끝낸 뒤에 본다.
    if let Some(id) = agy_id(target.harness, &target.msid)
        && agy_presence_held(home, &id)?
    {
        return Err(busy_agy());
    }
    let files = checked_files(home, &target)?;
    let Target {
        harness,
        msid,
        prior,
    } = target;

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
        prior_model_session_ids: prior,
        hermes_home: server_key.as_ref().and_then(|k| k.hermes_home.clone()),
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
            Ran::Finished(f) => f,
            Ran::Abandoned(e) => return Err(e),
            Ran::NotStarted(e) => {
                restore_and_drop(&trash, &moves)?;
                return Err(e);
            }
        };
        // 못 읽으면 판정하지 않는다: 기록을 남겨 다음에 뜰 때 다시 본다.
        let remains = conversation_remains(home, h, id).map_err(|e| {
            CoreError::failed(format!(
                "삭제 명령 뒤 대화가 남았는지 보지 못했다. 다음에 뜰 때 다시 본다 — {}",
                e.message
            ))
            .with_text("session.delete-incomplete", [])
        })?;
        if remains {
            restore_and_drop(&trash, &moves)?;
            return Err(CoreError::failed(
                failure.unwrap_or_else(|| format!("{h} 삭제 명령 뒤에도 대화가 남아 있다")),
            )
            .with_text("session.delete-failed", []));
        }
        crash(core, CrashPoint::AfterCommand)?;
    }

    if let Some(key) = &server_key {
        let mut server = match key.attach(core, locator(core).as_ref()).await {
            Ok(server) => server,
            Err(e) => {
                restore_and_drop(&trash, &moves)?;
                return Err(e);
            }
        };
        rec.command = Some(CommandMark {
            pid: None,
            started_at: now_ms(),
        });
        write_record(&rec_path, &rec)?;
        crash(core, CrashPoint::CommandSpawned)?;
        if let Some(id) = &msid {
            // 답을 못 받았어도 지워졌을 수 있어, 결과는 남았는지로 본다.
            let failure = server.delete(id).await.err();
            let remains = server.exists(id).await.map_err(|e| {
                CoreError::failed(format!(
                    "삭제 요청 뒤 대화가 남았는지 보지 못했다. 다음에 뜰 때 다시 본다 — {}",
                    e.message
                ))
                .with_text("session.delete-incomplete", [])
            })?;
            if remains {
                restore_and_drop(&trash, &moves)?;
                return Err(failure.unwrap_or_else(|| {
                    CoreError::failed(format!("{} 삭제 요청 뒤에도 대화가 남아 있다", key.harness))
                        .with_text("session.delete-failed", [])
                }));
            }
        }
        crash(core, CrashPoint::AfterCommand)?;
        delete_prior(&mut server, &rec.prior_model_session_ids).await;
    }

    // 6. 여기부터는 되돌리지 않는다.
    rec.committed = true;
    write_record(&rec_path, &rec)?;
    crash(core, CrashPoint::AfterCommit)?;
    Ok(hold)
}

/// 7단계: 서브 정리 → 세션 폴더 삭제 → 기록 삭제 → `trash/<id>/` 삭제 → `session.removed`·`sessions.changed`. 어느 하나가
/// 실패하면 거기서 멈추고 `trash/`와 기록을 남겨 다음에 뜰 때 이어서 한다(정리에 실패한 서브는 살아 있는 이름으로 남는다).
async fn finish(core: &Core, ws: Option<&str>, sid: &str) -> Result<Vec<SubReceipt>, CoreError> {
    let mut receipts = vec![];
    if let Some(ws) = ws {
        let meta = match workspace_store::get_session(core.paths(), ws, sid) {
            Ok(m) => Some(m),
            // 기록을 지운 뒤 죽었다.
            Err(e) if e.kind == ErrorKind::NotFound => None,
            Err(e) => return Err(e),
        };
        if let Some(meta) = meta {
            let ops = core.subagent_ops();
            let subs = if meta.parent_session_id.is_some() && meta.agent_name.is_some() {
                if meta.cleaned_at.is_some() {
                    vec![]
                } else {
                    vec![sid.to_owned()]
                }
            } else {
                ops.subs_of(core.clone(), ws.to_owned(), sid.to_owned())
                    .await?
            };
            for s in subs {
                let done = ops
                    .cleanup(core.clone(), ws.to_owned(), s.clone())
                    .await
                    .map_err(|e| {
                        CoreError::new(
                            e.kind,
                            format!(
                                "하니스 대화는 지웠고 서브 {s} 정리에서 멈췄다. 다음에 뜰 때 이어서 한다 — {}",
                                e.message
                            ),
                        ).with_text("session.delete-incomplete", [])
                    })?;
                // 받는 대로 core.log에 남긴다. 다음 서브에서 멈추면 모은 영수증은 버려지고, 정리된 서브는 다시 돌 때
                // 대상에서 빠져 되살리기 SHA를 다시 얻을 길이 없다.
                for receipt in done {
                    tracing::info!(sid, "삭제로 정리한 서브 영수증:\n{}", receipt.text);
                    receipts.push(receipt);
                }
            }
            crash(core, CrashPoint::AfterSubCleanup)?;
            match std::fs::remove_dir_all(core.paths().session_dir(ws, sid)) {
                Err(e) if e.kind() != IoKind::NotFound => {
                    return Err(CoreError::failed(format!(
                        "세션 폴더를 지우지 못했다. 다음에 뜰 때 이어서 한다 — {e}"
                    ))
                    .with_text("session.delete-incomplete", []));
                }
                _ => {}
            }
            crate::attachments::remove_session_folder(&core.paths().attachments_dir(), sid)
                .map_err(|e| {
                    CoreError::failed(format!(
                        "세션 첨부 폴더를 지우지 못했다. 다음에 뜰 때 이어서 한다 — {e}"
                    ))
                    .with_text("session.delete-incomplete", [])
                })?;
            settle_cleanup_progress(core, ws, sid).await?;
            workspace_store::delete_session(core, ws, sid).await?;
            crash(core, CrashPoint::AfterMetaDelete)?;
        }
    }
    remove_trash(core.paths(), sid)?;
    core.emit_all(Event::SessionRemoved(SessionRef {
        session_id: sid.to_owned(),
    }));
    if let Some(ws) = ws {
        core.session_meta_changed(ws);
    }
    crate::attachments::changed(core);
    Ok(receipts)
}

/// 기록을 지우기 전에, 지울 세션 묶음(그 세션과 그 아래 서브) 가운데 정리 표시가 남은 서브의 남은 정리 진행 기록
/// (`sessions/<세션 id>.cleanup.json`)을 처리한다: 영수증을 로그에 남기고 지운다. 정리 표시를 남긴 뒤 영수증을 로그에 남기기
/// 전에 죽은 정리다. 기록이 지워지면 워크스페이스 등록 때 복구(`recover_cleanup_progress`)가 그 서브를 찾지 못해 되살리기
/// SHA를 다시 얻을 길이 끊긴다. 처리하지 못하면 멈추고 다음에 뜰 때 다시 한다. 서브마다 그 세션 줄 안에서 한다.
async fn settle_cleanup_progress(core: &Core, ws: &str, sid: &str) -> Result<(), CoreError> {
    let sessions = workspace_store::list_sessions(core.paths(), ws)?;
    let mut tree = vec![sid.to_owned()];
    let mut i = 0;
    while i < tree.len() {
        for s in &sessions {
            if s.parent_session_id.as_deref() == Some(tree[i].as_str())
                && !tree.contains(&s.session_id)
            {
                tree.push(s.session_id.clone());
            }
        }
        i += 1;
    }
    for s in sessions.iter().filter(|s| tree.contains(&s.session_id)) {
        let (Some(name), Some(_)) = (&s.agent_name, &s.cleaned_at) else {
            continue;
        };
        let progress = core
            .paths()
            .sessions_dir(ws)
            .join(format!("{}.cleanup.json", s.session_id));
        core.queues()
            .session(&s.session_id)
            .run(|| async { crate::subagents::cleanup::recover_leftover(name, &progress) })
            .await?
            .map_err(|e| {
                CoreError::new(
                    e.kind,
                    format!(
                        "서브 {name}의 남은 정리 진행 기록을 처리하지 못해 기록을 지우지 않았다. 다음에 뜰 때 이어서 한다 — {}",
                        e.message
                    ),
                ).with_text("session.delete-incomplete", [])
            })?;
    }
    Ok(())
}

/// `trash/<id>/`를 지운다. `delete.json`은 마지막이다 — 안의 것을 지우다 멈추면 committed 기록이 남아 다음에 뜰 때 7단계를
/// 이어서 한다(먼저 지워지면 '기록을 쓰다 죽음'으로 읽혀 복구가 실패하고 core가 읽기 전용으로 뜬다).
fn remove_trash(paths: &crate::paths::Paths, sid: &str) -> Result<(), CoreError> {
    fn gone(r: std::io::Result<()>) -> std::io::Result<()> {
        match r {
            Err(e) if e.kind() == IoKind::NotFound => Ok(()),
            r => r,
        }
    }
    let (trash, record) = (paths.trash_session_dir(sid), paths.trash_delete_json(sid));
    for e in entries(&trash)? {
        let p = e.path();
        if p == record {
            continue;
        }
        let t = e.file_type().map_err(|x| unreadable(&p, x))?;
        gone(if t.is_dir() {
            std::fs::remove_dir_all(&p)
        } else {
            std::fs::remove_file(&p)
        })?;
    }
    gone(std::fs::remove_file(&record))?;
    // 기록까지 지웠으면 삭제는 끝났다. 빈 폴더를 못 지우면(부모 `trash/` 권한 등) 남겨 두고 다음에 뜰 때 다시 지운다
    // (`recover_one`이 기록 없는 폴더의 정리 실패를 읽기 전용 사유로 치지 않는다).
    if let Err(e) = gone(std::fs::remove_dir(&trash)) {
        tracing::warn!(
            sid,
            "빈 trash 폴더를 지우지 못했다. 다음에 뜰 때 다시 지운다 — {e}"
        );
    }
    Ok(())
}

// ─── 뜰 때 복구 ───

/// 소켓을 열기 전에 `trash/` 아래 남은 삭제를 `delete.json`으로 판정해 마무리하거나 되돌린다(spec/03 7.6절). 하나라도
/// 실패하면 첫 실패를 돌려준다(core는 읽기 전용으로 뜬다). 단 `committed`인 삭제의 7단계 실패는 core.log에만 남기고 실패로
/// 치지 않는다. 두 번 돌려도 결과가 같다.
pub async fn recover(core: &Core) -> Result<(), CoreError> {
    let mut names: Vec<String> = entries(&core.paths().trash_dir())
        .map_err(|e| CoreError::failed(format!("삭제 복구 — {}", e.message)))?
        .into_iter()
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
        // 기록이 없다(기록을 쓰다 죽음, 또는 기록까지 지우고 빈 폴더만 남음): 옮긴 것이 없다. 지우지 못해도 되돌릴 것이 없어
        // 읽기 전용 사유가 아니다 — core.log에 남기고 다음에 뜰 때 다시 지운다.
        Err(e) if e.kind() == IoKind::NotFound => {
            if let Err(e) = std::fs::remove_dir_all(&trash) {
                tracing::error!(
                    sid,
                    "삭제 복구: 기록 없는 trash 폴더를 지우지 못했다. 다음에 뜰 때 다시 지운다 — {e}"
                );
            }
            return Ok(());
        }
        Err(e) => return Err(e.into()),
    };
    let rec: DeleteRecord = serde_json::from_slice(&raw)
        .map_err(|e| CoreError::failed(format!("delete.json을 읽지 못했다: {e}")))?;
    check_moves(core, sid, &rec)?;
    if let Some(h) = rec.harness {
        for id in rec
            .model_session_id
            .iter()
            .chain(&rec.prior_model_session_ids)
        {
            if !valid_harness_id(h, id) {
                return Err(CoreError::failed(format!(
                    "delete.json의 하니스 세션 id 형식이 아니다: {id:?}"
                )));
            }
        }
    }
    let mut committed = rec.committed;
    let server_key = rec.harness.filter(|h| h.uses_server()).map(|h| ServerKey {
        harness: h,
        hermes_home: rec.hermes_home.clone(),
    });
    if !committed
        && rec.command.is_some()
        && let Some(key) = &server_key
    {
        let Some(mut server) = key.connected(core).await else {
            tracing::warn!(
                sid,
                "삭제 복구: {} 서버가 떠 있지 않아 다음에 뜰 때 판정한다",
                key.harness
            );
            return Ok(());
        };
        let remains = match &rec.model_session_id {
            Some(id) => server.exists(id).await,
            None => Ok(false),
        };
        match remains {
            Ok(true) => {}
            Ok(false) => {
                delete_prior(&mut server, &rec.prior_model_session_ids).await;
                let mut r = rec.clone();
                r.committed = true;
                write_record(&core.paths().trash_delete_json(sid), &r)?;
                committed = true;
            }
            Err(e) => {
                tracing::warn!(
                    sid,
                    "삭제 복구: 대화가 남았는지 묻지 못해 다음에 뜰 때 판정한다 — {e}"
                );
                return Ok(());
            }
        }
    } else if !committed && let Some(cmd) = &rec.command {
        wait_recorded_command(cmd).await;
        if let (Some(h), Some(id)) = (rec.harness, &rec.model_session_id)
            && !conversation_remains(core.home(), h, id)?
        {
            let mut r = rec.clone();
            r.committed = true;
            write_record(&core.paths().trash_delete_json(sid), &r)?;
            committed = true;
        }
    }
    if committed {
        // 7단계 실패는 읽기 전용 사유가 아니다: core.log에 남기고 `trash/<id>/`를 둔 채 넘어가 다음에 뜰 때 다시 한다
        // (spec/03 2.3·7.6절). 뜰 때 이어 한 삭제는 보낼 화면이 없어 영수증이 core.log에만 남는다(`finish`가 서브마다 남긴다).
        let done = async { finish(core, locate(core, sid)?.as_deref(), sid).await }.await;
        if let Err(e) = done {
            tracing::error!(
                sid,
                "삭제 복구: 7단계(정리·기록 삭제)에서 멈췄다. trash를 남기고 다음에 뜰 때 다시 한다 — {e}"
            );
        }
        return Ok(());
    }
    restore_and_drop(&trash, &rec.moves)
}

pub fn register(r: &mut Registry) {
    // 프로젝트 삭제는 고정과 관계없이 지우므로 `delete_session`이 아니라 여기서 거절한다(spec/02 2.2절).
    r.handle::<methods::SessionDelete, _, _>(|ctx, p| async move {
        let ws = match valid_session_id(&p.session_id) {
            true => locate(&ctx.core, &p.session_id)?,
            false => None,
        };
        if let Some(ws) = ws
            && ctx.core.settings().experimental_coordinator
            && workspace_store::get_session(ctx.core.paths(), &ws, &p.session_id)?
                .pinned_at
                .is_some()
        {
            return Err(
                CoreError::not_allowed("고정된 세션은 지울 수 없다. 고정을 먼저 푼다.")
                    .with_text("session.pinned", []),
            );
        }
        delete_session(&ctx.core, &p.session_id).await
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
