//! 세션 상태의 단일 주인: 생성·열기·이어 열기·붙이기·떼기·끝내기·이름, 목록 정렬과 트리, 활동 판정(spec/03 3.4·7.1~7.5절).
//! `RunningSessions`·`ViewerLookup`·`SessionLifecycle` 구현을 낸다.
//!
//! 주인: B3-2. 공유 상태(`Hub`)는 여기서 만들고, 같은 상태를 쓰는 `views`·`capture`·`board`·`harness_name`의 처리기도
//! 여기서 건다(그 모듈들의 `register`는 비어 있다).
//!
//! 줄: 세션 하나의 create·open·detach·focus와 끝내기는 그 세션 줄(`Queues::session`) 안에서 한다. 그래서 두 화면이
//! 동시에 떠나도 마지막 하나만 끝낸다. 입력·크기·초점은 서버가 받은 순서대로 세션마다 하나씩 돈다
//! (`Registry::handle_session_ordered`). 프롬프트(`session.sendPrompt`)는 붙여넣기 뒤 300ms·앞 프롬프트와 400ms를 기다리므로
//! 세션마다 따로 둔 프롬프트 줄(`prompt_lane`)에서 받은 순서대로 돈다(입력·크기·초점을 막지 않는다). 훅 처리(`capture`)는
//! 세션 줄을 잡지 않는다.
//!
//! 요청의 세션 id는 경로 조각으로 쓰이므로 `cli_dispatch::valid_session_id` 형식이 아니면 `invalid`다. 화면 크기는 cols·rows
//! 모두 1 이상이어야 한다(PTY를 건드리기 전에 거절한다).

pub mod list;
pub(crate) mod live;

use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::{Arc, LazyLock, Mutex, Weak};
use std::time::{Duration, Instant};

use base64::Engine;

use crate::adapter::opencode;
use crate::adapter::{HarnessLocator, LaunchReq};
use crate::chat_server::{self, ServerKey};
use crate::contracts::{
    CreatedSession, NewSession, Reopened, RunningSession, RunningSessions, SessionLifecycle,
    ViewerLookup,
};
use crate::core::{Core, HostId};
use crate::error::CoreError;
use crate::fsutil::now_iso;
use crate::git;
use crate::harness::Harness;
use crate::protocol::{
    App, Empty, Event, SessionClosePlanResult, SessionCreateResult, SessionDetachResult,
    SessionListItem, SessionOpenResult, SessionRef, Snapshot, methods,
};
use crate::registry::{BoxFuture, Ctx, Registry};
use crate::types::{Seat, SessionActivity, SessionKind, SessionMeta};
use crate::workspace_store::{self, SessionInit, SessionPatch};
use list::{ActivityInput, compute_activity, iso_ms, ms, now_ms, read_at, read_signal};
use live::{B64, Live, LiveInit};

/// 붙여넣기 뒤 `\r`까지(agy는 감싸지 않은 입력을 버린다).
pub const SUBMIT_DELAY: Duration = Duration::from_millis(300);
/// 앞 프롬프트의 `\r`과 다음 프롬프트 사이.
pub const PROMPT_GAP: Duration = Duration::from_millis(400);
/// 첫 지시를 붙여넣기 전에 화면이 준비되기를 기다리는 상한. 지나면 그대로 붙여넣는다. 막 깐 Hermes는 첫 화면까지 1분을 넘긴다.
const READY_WAIT: Duration = Duration::from_secs(120);
/// 출력이 이만큼 멎으면 처음 그리기가 끝난 것으로 본다.
const DRAWN_AFTER: Duration = Duration::from_millis(500);
/// 화면이 뜬 뒤 붙여넣은 첫 지시의 턴이 시작되기를 기다리는 시간. 지나면 `\r`을 한 번 더 보낸다.
const FIRST_TURN_WAIT: Duration = Duration::from_secs(10);
/// 활동 변화를 보는 주기(진행 중 → 모름은 출력이 멎은 지 60초 뒤라 이 주기로 본다).
const ACTIVITY_TICK: Duration = Duration::from_secs(5);
/// 크기를 모를 때(서브·`session new`)의 PTY 크기.
pub const DEFAULT_SIZE: (u16, u16) = (120, 40);
/// 하니스가 스스로 끝났을 때 남은 출력을 화면에 다 보내기를 기다리는 상한.
const EXIT_DRAIN_WAIT: Duration = Duration::from_millis(500);

/// 요청의 세션 id(경로 조각으로 쓰인다).
pub(crate) fn check_sid(sid: &str) -> Result<(), CoreError> {
    if crate::cli_dispatch::valid_session_id(sid) {
        Ok(())
    } else {
        Err(CoreError::invalid(format!(
            "세션 id 형식이 아니다: {sid:?}"
        )))
    }
}

/// 화면 크기(0이면 가상 터미널을 만들 수 없다).
fn check_size(cols: u16, rows: u16) -> Result<(), CoreError> {
    if cols == 0 || rows == 0 {
        return Err(CoreError::invalid(format!(
            "화면 크기가 0이다: {cols}x{rows}"
        )));
    }
    Ok(())
}

/// 프롬프트 줄 이름(세션 줄과 따로 받은 순서대로 돈다). `/`는 세션 id에 없어 세션 줄과 겹치지 않는다.
fn prompt_lane(sid: &str) -> String {
    format!("{sid}/prompt")
}

// ─── 공유 상태 ───

pub(crate) struct Hub {
    live: Mutex<HashMap<String, Arc<Live>>>,
    /// 세션 id → 워크스페이스 id(닫힌 세션 찾기).
    index: Mutex<HashMap<String, String>>,
    locator: Mutex<Arc<dyn HarnessLocator>>,
    pub(crate) board: crate::board::BoardState,
    pub(crate) names: crate::harness_name::Names,
}

impl Hub {
    fn new() -> Hub {
        Hub {
            live: Mutex::default(),
            index: Mutex::default(),
            locator: Mutex::new(crate::adapter::default_locator()),
            board: crate::board::BoardState::default(),
            names: crate::harness_name::Names::default(),
        }
    }

    pub(crate) fn get(&self, sid: &str) -> Option<Arc<Live>> {
        self.live.lock().expect("live").get(sid).cloned()
    }

    pub(crate) fn all(&self) -> Vec<Arc<Live>> {
        self.live.lock().expect("live").values().cloned().collect()
    }

    pub(crate) fn locator(&self) -> Arc<dyn HarnessLocator> {
        self.locator.lock().expect("locator").clone()
    }

    /// 세션 활동. 돌지 않는 세션과 셸 세션은 표시 없음.
    pub(crate) fn activity_of(&self, core: &Core, live: &Live) -> SessionActivity {
        if live.harness.is_none() {
            return SessionActivity::Idle;
        }
        let p = core.paths();
        let viewed = workspace_store::get_session(p, &live.ws, &live.sid)
            .ok()
            .and_then(|m| m.last_opened_at.as_deref().and_then(iso_ms));
        let (end_at, end_failed) = read_signal(&p.turn_signal_json(&live.ws, &live.sid));
        compute_activity(
            ActivityInput {
                start_at: read_at(&p.turn_start_json(&live.ws, &live.sid)),
                end_at,
                end_failed,
                last_output_at: live.handle.last_output_at().map(ms),
                viewed_at: viewed,
            },
            now_ms(),
        )
    }

    /// 활동이 바뀌었으면 `sessions.changed`(워크스페이스마다 한 번).
    pub(crate) fn refresh_activity(&self, core: &Core, lives: &[Arc<Live>]) {
        let mut changed: BTreeSet<String> = BTreeSet::new();
        for l in lives {
            let a = self.activity_of(core, l);
            let mut last = l.last_activity.lock().expect("activity");
            if *last != Some(a) {
                *last = Some(a);
                changed.insert(l.ws.clone());
            }
        }
        for ws in changed {
            core.session_meta_changed(&ws);
        }
    }

    /// 세션이 든 워크스페이스. 도는 세션·기억해 둔 자리 먼저, 없으면 워크스페이스를 훑는다.
    pub(crate) fn locate(
        &self,
        core: &Core,
        sid: &str,
    ) -> Result<(String, SessionMeta), CoreError> {
        let p = core.paths();
        let known = self
            .get(sid)
            .map(|l| l.ws.clone())
            .or_else(|| self.index.lock().expect("index").get(sid).cloned());
        if let Some(ws) = known
            && let Ok(m) = workspace_store::get_session(p, &ws, sid)
        {
            return Ok((ws, m));
        }
        let mut found = None;
        if let Ok(rd) = std::fs::read_dir(p.workspaces_dir()) {
            let mut idx = self.index.lock().expect("index");
            for e in rd.flatten() {
                let ws = e.file_name().to_string_lossy().into_owned();
                if ws.starts_with('.') {
                    continue;
                }
                let Ok(list) = workspace_store::list_sessions(p, &ws) else {
                    continue;
                };
                for m in list {
                    idx.insert(m.session_id.clone(), ws.clone());
                    if m.session_id == sid {
                        found = Some((ws.clone(), m));
                    }
                }
            }
        }
        found.ok_or_else(|| {
            CoreError::not_found(format!("세션이 없다: {sid}")).with_text("session.not-found", [])
        })
    }
}

type HubMap = HashMap<usize, Weak<Hub>>;
static HUBS: LazyLock<Mutex<HubMap>> = LazyLock::new(Mutex::default);

fn key(core: &Core) -> usize {
    Arc::as_ptr(&core.0) as usize
}

pub(crate) fn hub_of(core: &Core) -> Option<Arc<Hub>> {
    HUBS.lock()
        .expect("hubs")
        .get(&key(core))
        .and_then(Weak::upgrade)
}

/// 하니스 실행 파일·환경을 찾는 자리를 바꾼다(시험이 가짜 하니스를 가리킬 때).
pub fn set_locator(core: &Core, locator: Arc<dyn HarnessLocator>) {
    if let Some(h) = hub_of(core) {
        *h.locator.lock().expect("locator") = locator;
    }
}

// ─── 띄우기 ───

struct SpawnSpec {
    ws: String,
    sid: String,
    harness: Option<Harness>,
    shell: Option<String>,
    cwd: PathBuf,
    resume: bool,
    model_session_id: Option<String>,
    hermes_home: Option<PathBuf>,
    launch_args: Vec<String>,
    parent: Option<String>,
    seat: Seat,
    desktop: bool,
    model: Option<String>,
    effort: Option<String>,
    title: Option<String>,
    prompt: Option<String>,
    files: Vec<String>,
    size: (u16, u16),
}

/// 실행 계획 → 턴 시작 표시 지우기 → PTY 띄우기 → 도는 세션 등록(spec/03 7.1절 2·3단계). 세션 줄 안에서 부른다.
/// 앞 대화를 이었는지를 함께 낸다.
async fn spawn_session(
    core: &Core,
    hub: &Arc<Hub>,
    s: SpawnSpec,
) -> Result<(Arc<Live>, bool), CoreError> {
    let reservation = core.reserve_spawn()?;
    let req = LaunchReq {
        workspace_id: s.ws.clone(),
        session_id: s.sid.clone(),
        harness: s.harness,
        shell: s.shell.clone(),
        cwd: s.cwd.clone(),
        resume: s.resume,
        model_session_id: s.model_session_id.clone(),
        hermes_home: s.hermes_home.clone(),
        launch_args: s.launch_args.clone(),
        seat: s.seat,
        desktop: s.desktop,
        model: s.model.clone(),
        effort: s.effort.clone(),
        title: s.title.clone(),
        prompt: s.prompt.clone(),
        files: s.files.clone(),
        cols: s.size.0,
        rows: s.size.1,
    };
    let locator = hub.locator();
    let launch = crate::adapter::plan(core, locator.as_ref(), &req).await?;
    let _ = std::fs::remove_file(core.paths().turn_start_json(&s.ws, &s.sid));
    let server = s.harness.filter(|h| h.uses_server()).map(|h| ServerKey {
        harness: h,
        hermes_home: launch.hermes_home.clone(),
    });
    if let Err(e) = keep_hermes_chat(core, &s, &launch).await {
        if let (false, Some(key), Some(id)) = (s.resume, &server, &launch.model_session_id) {
            chat_server::discard(core, key, id).await;
        }
        return Err(e);
    }
    let handle = match core.pty_host().spawn(launch.plan.clone()) {
        Ok(handle) => handle,
        Err(e) => {
            if let (false, Some(key), Some(id)) = (s.resume, &server, &launch.model_session_id) {
                chat_server::discard(core, key, id).await;
            }
            return Err(e);
        }
    };
    if s.resume && s.model_session_id.is_some() && launch.model_session_id.is_none() {
        let patch = SessionPatch {
            model_session_id: Some(None),
            ..Default::default()
        };
        if let Err(e) = workspace_store::update_session(core, &s.ws, &s.sid, patch).await {
            tracing::warn!(session = s.sid, "modelSessionId를 비우지 못했다: {e}");
        }
    }
    // claude를 이어 열 기록이 없어 새 id로 띄웠다: 첫 훅을 기다리지 않고 지금 적는다(그 사이 지워도 새 기록까지 지운다).
    // 적은 뒤에 띄운 것으로 답한다. 못 적으면 띄운 PTY를 닫고 실패로 답한다(삭제가 모르는 하니스 기록이 생기지 않게).
    if s.harness == Some(Harness::Claude)
        && let Some(new) = &launch.model_session_id
        && Some(new) != s.model_session_id.as_ref()
        && *new != s.sid
        && let Err(e) = crate::transcript::adopt_claude_id(core, &s.ws, &s.sid, new).await
    {
        if let Err(c) = handle.close_replay().await {
            tracing::warn!(session = s.sid, "replay.log를 온전히 닫지 못했다: {c}");
        }
        handle.terminate().await;
        return Err(CoreError::new(
            e.kind,
            format!(
                "새 claude 세션 id를 적지 못해 띄우지 않았다 — {}",
                e.message
            ),
        ));
    }
    let (guard, op) = reservation.commit();
    let live = Arc::new(Live::new(
        LiveInit {
            ws: s.ws.clone(),
            sid: s.sid.clone(),
            harness: s.harness,
            parent: s.parent.clone(),
            cwd: s.cwd.clone(),
            handle: handle.clone(),
            after_start: launch.command_after_turn_start.clone(),
            agy_csrf_token: launch.agy_csrf_token.clone(),
            model_session_id: launch.model_session_id.clone().or(match s.harness {
                Some(Harness::Claude) => Some(s.sid.clone()),
                _ => None,
            }),
            server,
        },
        guard,
    ));
    hub.live
        .lock()
        .expect("live")
        .insert(s.sid.clone(), live.clone());
    hub.index
        .lock()
        .expect("index")
        .insert(s.sid.clone(), s.ws.clone());
    // 세션 맵에 넣은 뒤 수락 작업을 놓는다(맵 잠금 밖).
    drop(op);
    tokio::spawn(live::pump(core.downgrade(), live.clone()));
    if s.harness == Some(Harness::Hermes) {
        let (core, hub, live) = (core.clone(), hub.clone(), live.clone());
        tokio::spawn(async move {
            // 대화가 이미 있으니 넣지 않은 이름을 지금 넣는다.
            crate::harness_name::flush(&core, &hub, &live.ws, &live.sid).await;
        });
    }
    if let (Some(prompt), Some(id)) = (launch.api_prompt, launch.model_session_id) {
        let (core, live) = (core.clone(), live.clone());
        tokio::spawn(async move {
            let instructions = core.paths().claude_instructions_md(&live.ws, &live.sid);
            let ended = || live.is_ended();
            let Err(e) =
                opencode::send_first_prompt(&core, &id, &prompt, &instructions, ended).await
            else {
                return;
            };
            tracing::warn!(session = live.sid, "첫 지시를 API로 보내지 못했다: {e}");
            // 답만 못 받았을 수 있다. 닿지 않은 것이 확실할 때만 화면에 붙여넣는다(같은 지시가 두 번 돌지 않게).
            if !live.is_ended()
                && opencode::is_blank(&core, &id).await
                && let Err(e) = send_prompt_live(&live, &prompt.text).await
            {
                tracing::warn!(session = live.sid, "첫 지시를 넣지 못했다: {e}");
            }
        });
    }
    if let Some(prompt) = launch.late_prompt {
        let (live, mark) = (live.clone(), core.paths().turn_start_json(&s.ws, &s.sid));
        tokio::spawn(async move {
            let started = || mark.exists();
            if let Err(e) = send_first_prompt(&live, &prompt, FIRST_TURN_WAIT, started).await {
                tracing::warn!(session = live.sid, "첫 지시를 넣지 못했다: {e}");
            }
        });
    }
    let (weak, hub2, l2) = (core.downgrade(), hub.clone(), live.clone());
    tokio::spawn(async move {
        let info = l2.handle.wait().await;
        let Some(core) = weak.upgrade() else { return };
        let sid = l2.sid.clone();
        let _ = core
            .queues()
            .session(&sid)
            .run(|| end_session(&core, &hub2, &l2, Some(info.code)))
            .await;
    });
    Ok((live, launch.continued))
}

/// hermes의 대화는 실행 계획을 세우면서 만들어진다. 화면을 띄우기 전에 그 대화를 세션 기록에 적는다.
async fn keep_hermes_chat(
    core: &Core,
    s: &SpawnSpec,
    launch: &crate::adapter::Launch,
) -> Result<(), CoreError> {
    let (Some(home), Some(id)) = (&launch.hermes_home, &launch.model_session_id) else {
        return Ok(());
    };
    if s.hermes_home.as_ref() != Some(home) || s.model_session_id.as_ref() != Some(id) {
        let patch = SessionPatch {
            model_session_id: Some(Some(id.clone())),
            hermes_home: Some(ergane_platform::path::stored(home)),
            ..Default::default()
        };
        workspace_store::update_session(core, &s.ws, &s.sid, patch).await?;
    }
    Ok(())
}

/// 끝내는 순서(spec/03 7.4절): 진행 중인 턴 기록 → (스스로 끝났으면 남은 출력 보내기) → `replay.log` 닫기 → SIGTERM·3초·SIGKILL → `closedAt` →
/// `session.exit`·`sessions.changed`. 이미 끝났거나 끝내는 중이면 거짓. 세션 줄 안에서 부른다.
pub(crate) async fn end_session(
    core: &Core,
    hub: &Hub,
    live: &Arc<Live>,
    exit_code: Option<i32>,
) -> bool {
    if !live.claim_end() {
        return false;
    }
    let viewers = live.viewers();
    let conversation = live.model_session_id.lock().expect("msid").clone();
    if let (Some(key), Some(id)) = (&live.server, &conversation) {
        chat_server::interrupt(core, key, id).await;
    }
    if let Some(h) = live.harness
        && let Err(e) = core
            .turn_events()
            .session_ended(core.clone(), live.target(h))
            .await
    {
        tracing::warn!(session = live.sid, "끝날 때 턴을 기록하지 못했다: {e}");
    }
    if exit_code.is_some() {
        // 스스로 끝났다: 남은 출력을 화면과 replay.log에 다 넘긴 뒤 닫고 `session.exit`을 보낸다.
        live.wait_pumped(EXIT_DRAIN_WAIT).await;
    }
    // 닫기에는 시한이 있다(디스크가 멈춰도 SIGTERM이 밀리지 않게). 못 닫은 것(쓰기 실패·시한)은 로그에 남기고 다음 단계로 간다.
    if let Err(e) = live.handle.close_replay().await {
        tracing::warn!(session = live.sid, "replay.log를 온전히 닫지 못했다: {e}");
    }
    let info = live.handle.terminate().await;
    if live.harness == Some(Harness::Opencode) {
        unlink_opencode_chat(core, &live.ws, &live.sid);
    }
    {
        let mut map = hub.live.lock().expect("live");
        if map.get(&live.sid).is_some_and(|l| Arc::ptr_eq(l, live)) {
            map.remove(&live.sid);
        }
    }
    live.release_running();
    if live.harness == Some(Harness::Opencode) {
        opencode::stop_later(core);
    }
    let patch = SessionPatch {
        closed_at: Some(Some(now_iso())),
        ..Default::default()
    };
    if let Err(e) = workspace_store::update_session(core, &live.ws, &live.sid, patch).await {
        tracing::warn!(session = live.sid, "closedAt을 쓰지 못했다: {e}");
    }
    let code = exit_code.unwrap_or(info.code);
    live.emit_exit(core, &viewers, code, exit_code.is_some());
    core.session_meta_changed(&live.ws);
    true
}

/// 이 세션이 어느 대화를 보는지 opencode 플러그인에 알려 둔 파일을 지운다.
fn unlink_opencode_chat(core: &Core, ws: &str, sid: &str) {
    if let Ok(meta) = workspace_store::get_session(core.paths(), ws, sid) {
        opencode::unlink(core, ws, sid, meta.model_session_id.iter());
    }
}

/// 화면 하나를 뗀다. 붙은 화면·붙을 화면이 하나도 남지 않으면 끝낸다. `explicit`(`session.detach`)이면 붙을 화면 예약도
/// 바로 푼다. 연결 끊김이면 붙을 화면은 30초가 지나야 푼다. 세션 줄 안에서 부른다.
async fn detach_in_lane(
    core: &Core,
    hub: &Hub,
    live: &Arc<Live>,
    host: &str,
    explicit: bool,
) -> bool {
    if live.is_ended() {
        return false;
    }
    let empty = {
        let mut out = live.out.lock().expect("out");
        let remote = out.is_remote(host);
        let r = if explicit || out.is_viewer(host) {
            out.detach(host)
        } else {
            None
        };
        live.apply_resize(core, &mut out, r);
        out.expire_pending(Instant::now(), |h| core.host(h).is_some());
        // 다른 기기의 화면이 떠나는 것으로는 끝내지 않는다(spec/03 7.4절).
        !remote && out.is_empty()
    };
    if empty {
        return end_session(core, hub, live, None).await;
    }
    false
}

/// 붙을 화면 30초 기한이 지나면 다시 본다.
fn schedule_pending_check(core: &Core, hub: &Arc<Hub>, live: &Arc<Live>) {
    let (weak, hub, live) = (core.downgrade(), hub.clone(), live.clone());
    tokio::spawn(async move {
        tokio::time::sleep(crate::views::PENDING_GRACE).await;
        let Some(core) = weak.upgrade() else { return };
        let sid = live.sid.clone();
        let _ = core
            .queues()
            .session(&sid)
            .run(|| async {
                if live.is_ended() {
                    return;
                }
                let empty = {
                    let mut out = live.out.lock().expect("out");
                    out.expire_pending(Instant::now(), |h| core.host(h).is_some());
                    out.is_empty()
                };
                if empty {
                    end_session(&core, &hub, &live, None).await;
                }
            })
            .await;
    });
}

/// 그 화면들을 붙을 화면으로 잡고 `session.openTab`을 보낸다. 다른 기기의 화면은 알리기만 하고 붙을 화면으로 치지 않는다.
fn reserve_viewers(core: &Core, hub: &Arc<Hub>, live: &Arc<Live>, hosts: &[HostId]) {
    if hosts.is_empty() {
        return;
    }
    {
        let mut out = live.out.lock().expect("out");
        for h in hosts {
            if core.host(h).is_some_and(|i| i.remote) {
                continue;
            }
            out.reserve(h, Instant::now());
        }
    }
    for h in hosts {
        core.emit_to(
            h,
            Event::SessionOpenTab(SessionRef {
                session_id: live.sid.clone(),
            }),
        );
    }
    schedule_pending_check(core, hub, live);
}

/// 화면을 스냅숏과 함께 붙이고 답을 직접 넣는다(넘침 중이면 출력을 다시 흐르게 한다, spec/03 7.3절). 답의 크기는
/// 스냅숏을 뜬 PTY 크기다. 이 화면이 주인이 되어 크기가 바뀌면 답 뒤에 `session.size`가 간다. 답을 넣지 못하면 붙이지
/// 않는다.
fn attach_and_reply<T: serde::Serialize + Clone>(
    ctx: &Ctx,
    live: &Arc<Live>,
    host: &str,
    size: (u16, u16),
    make: impl FnOnce(Snapshot, (u16, u16)) -> T,
) -> Result<T, CoreError> {
    let core = &ctx.core;
    let mut out = live.out.lock().expect("out");
    // 넘침 세대·스냅숏·답·붙이기를 출력 보내기와 같은 잠금 안에서 한다(그 사이 넘침을 놓치지 않는다).
    let epoch = core.host_overflow_epoch(host);
    let snap = live.handle.snapshot();
    let result = make(
        Snapshot {
            seq: snap.seq,
            data_base64: B64.encode(&snap.data),
        },
        live.handle.size(),
    );
    core.reply_snapshot_and_resume(ctx, epoch, &result)?;
    let remote = core.host(host).is_some_and(|h| h.remote);
    let resize = out.attach(host, remote, size, snap.seq);
    live.apply_resize(core, &mut out, resize);
    Ok(result)
}

/// 새로 띄운 세션에 화면을 붙이지 못했고 붙은 화면도 붙을 화면도 없으면 끝낸다. 세션 줄 안에서 부른다.
async fn end_if_unviewed(core: &Core, hub: &Hub, live: &Arc<Live>) {
    if live.out.lock().expect("out").is_empty() {
        end_session(core, hub, live, None).await;
    }
}

/// 붙인 뒤 그 화면이 이미 떠났으면(끊김 처리가 먼저 돌았다) 스스로 뗀다.
async fn drop_if_gone(core: &Core, hub: &Hub, live: &Arc<Live>, host: &str) {
    if core.host(host).is_none() {
        detach_in_lane(core, hub, live, host, true).await;
    }
}

fn host_of(ctx: &Ctx) -> Result<HostId, CoreError> {
    ctx.conn
        .host_id
        .clone()
        .ok_or_else(|| CoreError::not_allowed("화면 연결만 부를 수 있다"))
}

/// 다른 기기의 화면이 세션을 띄우려 하면, 그 세션을 함께 열 이 기기의 데스크톱 화면(spec/03 7.4절). 이 기기의 화면이 띄우면 없다.
fn desktop_for_remote(core: &Core, host: &str) -> Result<Vec<HostId>, CoreError> {
    if !core.host(host).is_some_and(|h| h.remote) {
        return Ok(vec![]);
    }
    core.local_desktop().map(|h| vec![h]).ok_or_else(|| {
        CoreError::failed("원격 기기의 데스크톱 앱이 꺼져 있다").with_text("remote.app-off", [])
    })
}

/// 세션을 여는 화면에 데스크톱 앱이 있는가. 지시문에 브라우저 절을 넣을지 정한다(spec/05 1.6절).
fn has_desktop(core: &Core, hosts: &[HostId]) -> bool {
    hosts
        .iter()
        .any(|h| core.host(h).and_then(|i| i.app) == Some(App::Desktop))
}

fn live_of(hub: &Hub, sid: &str) -> Result<Arc<Live>, CoreError> {
    hub.get(sid).filter(|l| !l.is_ended()).ok_or_else(|| {
        CoreError::not_found(format!("도는 세션이 아니다: {sid}"))
            .with_text("session.not-running", [])
    })
}

/// 세션의 작업 폴더: 격리 서브는 worktree(남아 있으면), 격리하지 않은 서브는 부모의 작업 폴더, 아니면 워크스페이스 폴더.
pub(crate) fn session_cwd(core: &Core, ws: &str, meta: &SessionMeta) -> PathBuf {
    let tree_of = |m: &SessionMeta| {
        let tree = core.paths().tree_dir(ws, m.agent_name.as_deref()?);
        tree.is_dir().then_some(tree)
    };
    if let Some(tree) = tree_of(meta) {
        return tree;
    }
    // 세션은 세 단계까지라 worktree를 가진 부모는 바로 위 하나뿐이다(spec/02 4.7절).
    let parent = meta
        .parent_session_id
        .as_deref()
        .filter(|_| meta.isolated != Some(true))
        .and_then(|p| workspace_store::get_session(core.paths(), ws, p).ok());
    parent
        .as_ref()
        .and_then(tree_of)
        .unwrap_or_else(|| workspace_path(core, ws))
}

/// 이 세션이 도는 격리 worktree(자기 것, 격리하지 않은 서브면 부모의 것)의 폴더가 사라졌으면 다시 만든다. 자기 것을 다시
/// 만들었으면 하니스에 알릴 안내문을 낸다.
async fn restore_trees(
    core: &Core,
    ws: &str,
    meta: &SessionMeta,
) -> Result<Option<String>, CoreError> {
    let root = workspace_path(core, ws);
    let parent = meta
        .parent_session_id
        .as_deref()
        .and_then(|p| workspace_store::get_session(core.paths(), ws, p).ok())
        .filter(|p| p.cleaned_at.is_none());
    let mut base = root.clone();
    let mut notice = None;
    for m in parent.iter().chain([meta]) {
        let Some(name) = m.agent_name.as_deref().filter(|_| m.isolated == Some(true)) else {
            continue;
        };
        let tree = core.paths().tree_dir(ws, name);
        if !tree.is_dir() {
            git::restore_worktree(&base, &tree, name)
                .await
                .map_err(|e| {
                    CoreError::new(
                        e.kind,
                        format!("{name}의 작업 폴더를 다시 만들지 못했다 — {}", e.message),
                    )
                })?;
            crate::trust::trust_isolated_worktree(core.home(), &tree);
            tracing::info!(name, "사라진 격리 worktree를 다시 만들었다");
            if m.session_id == meta.session_id {
                notice = Some(match git::list_missing_paths(&root).await {
                    Ok(missing) => format!(
                        "{}\n\n{}",
                        git::RESTORED_NOTICE,
                        git::isolation_preamble(&root, &tree, &missing)
                    ),
                    Err(_) => git::RESTORED_NOTICE.to_owned(),
                });
            }
        }
        base = tree;
    }
    Ok(notice)
}

fn workspace_path(core: &Core, ws: &str) -> PathBuf {
    workspace_store::read_workspace(core.paths(), ws)
        .ok()
        .and_then(|d| d.workspace_path().map(PathBuf::from))
        .unwrap_or_default()
}

/// 새 세션 칸: claude는 미리 발급한 id가 곧 하니스 세션 id다. opencode의 대화 id도 미리 발급한다
/// (`conversation`). codex·agy의 이름은 하니스 세션이 생긴 뒤 넣는다.
fn add_new_session(
    doc: &mut workspace_store::WorkspaceDoc,
    init: &SessionInit,
    conversation: Option<String>,
    now: &str,
) -> Result<SessionMeta, CoreError> {
    let (meta, _) = doc.add_session(init, now)?;
    let issued = match init.model {
        Some(Harness::Claude) => Some(init.session_id.clone()),
        _ => conversation,
    };
    if issued.is_some() {
        doc.update_session(
            &init.session_id,
            &SessionPatch {
                model_session_id: Some(issued),
                ..Default::default()
            },
            now,
        )?;
    }
    Ok(meta)
}

fn session_init(
    sid: &str,
    harness: Option<Harness>,
    kind: SessionKind,
    shell: Option<String>,
    title: Option<String>,
) -> SessionInit {
    let mut init = match harness {
        Some(h) if kind == SessionKind::Cli => SessionInit::new(sid, h, SessionKind::Cli),
        _ => SessionInit::shell(sid, shell),
    };
    if let Some(t) = title.filter(|t| !t.trim().is_empty()) {
        if matches!(
            harness,
            Some(Harness::Codex | Harness::Agy | Harness::Opencode | Harness::Hermes)
        ) {
            init.pending_harness_title = Some(t.clone());
        }
        init.title = Some(t);
    }
    init
}

struct CreateSpec {
    ws: String,
    desktop: bool,
    init: SessionInit,
    cwd: PathBuf,
    prompt: Option<String>,
    files: Vec<String>,
    size: (u16, u16),
}

/// 등록 → 띄우기(spec/03 7.1절). 띄우지 못하면 등록을 되돌린다. 새 세션 줄 안에서 부른다.
async fn create_in_lane(
    core: &Core,
    hub: &Arc<Hub>,
    c: CreateSpec,
) -> Result<Arc<Live>, CoreError> {
    let sid = c.init.session_id.clone();
    let init = c.init.clone();
    let conversation = (init.model == Some(Harness::Opencode) && init.kind == SessionKind::Cli)
        .then(opencode::new_conversation_id);
    let issued = conversation.clone();
    let refuse = workspace_store::refuse_while_deleting(core, &c.ws);
    workspace_store::mutate(core, &c.ws, move |doc, now| {
        refuse()?;
        add_new_session(doc, &init, issued, now)
    })
    .await?;
    if let Err(e) = std::fs::create_dir_all(core.paths().session_dir(&c.ws, &sid)) {
        rollback_registration(core, &c.ws, &sid, "세션 폴더를 만들지 못한 뒤").await;
        return Err(e.into());
    }
    let spec = SpawnSpec {
        ws: c.ws.clone(),
        sid: sid.clone(),
        harness: c.init.model.filter(|_| c.init.kind == SessionKind::Cli),
        shell: c.init.shell.clone(),
        cwd: c.cwd,
        resume: false,
        model_session_id: conversation.clone(),
        hermes_home: None,
        launch_args: c.init.launch_args.clone(),
        parent: c.init.parent_session_id.clone(),
        seat: Seat::of(c.init.parent_session_id.as_deref(), c.init.agent_role),
        desktop: c.desktop,
        model: c.init.sub_model.clone(),
        effort: c.init.sub_effort.clone(),
        title: c.init.title.clone(),
        prompt: c.prompt,
        files: c.files,
        size: c.size,
    };
    match spawn_session(core, hub, spec).await {
        Ok((l, _)) => {
            core.session_meta_changed(&c.ws);
            Ok(l)
        }
        Err(e) => {
            if let Some(id) = &conversation {
                let key = ServerKey {
                    harness: Harness::Opencode,
                    hermes_home: None,
                };
                chat_server::discard(core, &key, id).await;
            }
            rollback_registration(core, &c.ws, &sid, "띄우기 실패 뒤").await;
            Err(e)
        }
    }
}

/// 기록과 세션 폴더(지시문·크기 기록)를 함께 지운다.
async fn rollback_registration(core: &Core, ws: &str, sid: &str, when: &str) {
    if let Err(e) = workspace_store::delete_session(core, ws, sid).await {
        tracing::error!(session = sid, "{when} 등록을 되돌리지 못했다: {e}");
    }
}

/// 끝난 세션을 이어 연다(셸은 같은 셸을 새로 띄운다). 실패하면 기록을 그대로 둔다. 세션 줄 안에서 부른다.
/// 앞 대화를 이었는지를 함께 낸다.
async fn resume_in_lane(
    core: &Core,
    hub: &Arc<Hub>,
    ws: &str,
    meta: &SessionMeta,
    desktop: bool,
    size: (u16, u16),
    prompt: Option<String>,
) -> Result<(Arc<Live>, bool), CoreError> {
    if core.paths().trash_session_dir(&meta.session_id).exists() {
        return Err(deleting(&meta.session_id));
    }
    if meta.cleaned_at.is_some() {
        return Err(
            CoreError::not_found("정리된 서브는 다시 열 수 없다").with_text("agent.gone", [])
        );
    }
    let notice = restore_trees(core, ws, meta).await?;
    let prompt = prompt.map(|p| match notice {
        Some(n) => format!("{n}\n\n{p}"),
        None => p,
    });
    let shell = meta.kind == Some(SessionKind::Shell);
    let spec = SpawnSpec {
        ws: ws.to_owned(),
        sid: meta.session_id.clone(),
        harness: if shell { None } else { meta.model },
        shell: meta.shell.clone(),
        cwd: session_cwd(core, ws, meta),
        resume: !shell,
        model_session_id: meta.model_session_id.clone(),
        hermes_home: meta.hermes_home.as_ref().map(PathBuf::from),
        launch_args: meta.launch_args.clone().unwrap_or_default(),
        parent: meta.parent_session_id.clone(),
        seat: Seat::of(meta.parent_session_id.as_deref(), meta.agent_role),
        desktop,
        model: meta.sub_model.clone(),
        effort: meta.sub_effort.clone(),
        title: meta.title.clone(),
        prompt,
        files: vec![],
        size,
    };
    let opened = spawn_session(core, hub, spec).await?;
    let patch = SessionPatch {
        closed_at: Some(None),
        last_chatted_at: Some(now_iso()),
        ..Default::default()
    };
    if let Err(e) = workspace_store::update_session(core, ws, &meta.session_id, patch).await {
        tracing::warn!(session = meta.session_id, "열린 표시를 쓰지 못했다: {e}");
    }
    core.session_meta_changed(ws);
    Ok(opened)
}

fn deleting(sid: &str) -> CoreError {
    CoreError::not_found(format!("삭제 중인 세션이다: {sid}")).with_text("session.deleting", [])
}

/// 메인 세션을 고정하거나 푼다(spec/02 2.2절). 바뀌었으면 참이다. 이미 고정된 것은 처음 고정한 시각을 지킨다.
pub(crate) async fn set_pinned(
    core: &Core,
    ws: &str,
    sid: &str,
    pinned: bool,
) -> Result<bool, CoreError> {
    if !core.settings().experimental_coordinator {
        return Err(CoreError::not_allowed(
            "실험 기능 '코디네이터'가 꺼져 있어 고정할 수 없다. 사용자가 설정에서 켠다.",
        )
        .with_text("session.pin-off", []));
    }
    let id = sid.to_owned();
    let changed = workspace_store::mutate(core, ws, move |doc, now| {
        let meta = doc
            .sessions()
            .into_iter()
            .find(|s| s.session_id == id)
            .ok_or_else(|| CoreError::not_found(format!("세션이 없다: {id}")))?;
        if meta.parent_session_id.is_some() {
            return Err(CoreError::not_allowed("서브 세션은 고정할 수 없다."));
        }
        if meta.model.is_none() {
            return Err(CoreError::not_allowed("셸 세션은 고정할 수 없다."));
        }
        if meta.pinned_at.is_some() == pinned {
            return Ok(false);
        }
        let patch = SessionPatch {
            pinned_at: Some(pinned.then(|| now.to_owned())),
            ..Default::default()
        };
        doc.update_session(&id, &patch, now)?;
        Ok(true)
    })
    .await?;
    if changed {
        core.session_meta_changed(ws);
    }
    Ok(changed)
}

// ─── 프롬프트 ───

/// 하니스가 붙여넣기를 받겠다고 알렸고 처음 그리기가 끝났는가. codex는 알린 뒤에도 그리기 전까지 들어온 입력을 버린다.
fn takes_paste(live: &Live) -> bool {
    const ASKED: &[u8] = b"\x1b[?2004h";
    let quiet = |at: std::time::SystemTime| at.elapsed().is_ok_and(|past| past >= DRAWN_AFTER);
    live.handle.last_output_at().is_some_and(quiet)
        && live
            .handle
            .snapshot()
            .data
            .windows(ASKED.len())
            .any(|w| w == ASKED)
}

/// 명령줄에 다 들어가지 않은 첫 지시를 화면이 준비되면 붙여넣는다. 준비를 잘못 보면 글은 남고 `\r`만 사라지므로, `limit` 안에 턴이
/// 시작되지 않으면(`started`) `\r`을 한 번만 더 보낸다(spec/03 15.4절).
async fn send_first_prompt(
    live: &Live,
    text: &str,
    limit: Duration,
    started: impl Fn() -> bool,
) -> Result<(), CoreError> {
    let until = Instant::now() + READY_WAIT;
    while Instant::now() < until && !live.is_ended() && !takes_paste(live) {
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    send_prompt_live(live, text).await?;
    let until = Instant::now() + limit;
    while Instant::now() < until {
        if started() || live.is_ended() {
            return Ok(());
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    live.handle.write(b"\r")
}

/// 글을 괄호 붙여넣기로 넣고 300ms 뒤 `\r`. 세션마다 줄을 세우고 앞 프롬프트의 `\r`과 400ms 간격을 둔다(spec/03 7.3절).
pub(crate) async fn send_prompt_live(live: &Live, text: &str) -> Result<(), CoreError> {
    if text.is_empty() {
        return Err(CoreError::invalid("빈 프롬프트다"));
    }
    // 붙여넣기 끝 표시 `ESC[201~`가 글에 섞여 들어오면 뒤가 하니스 키 입력이 된다. 개행·탭을 뺀 제어문자를 지운다.
    let clean: String = text
        .chars()
        .filter(|c| !c.is_control() || matches!(c, '\n' | '\r' | '\t'))
        .collect();
    send_line(live, format!("\x1b[200~{clean}\x1b[201~").as_bytes()).await
}

/// 명령을 감싸지 않고 넣고 300ms 뒤 `\r`(첫 턴 뒤 `/remote-control`).
pub(crate) async fn send_command_live(live: &Live, text: &str) -> Result<(), CoreError> {
    send_line(live, text.as_bytes()).await
}

async fn send_line(live: &Live, body: &[u8]) -> Result<(), CoreError> {
    let mut last = live.prompt.lock().await;
    if let Some(t) = *last {
        tokio::time::sleep_until((t + PROMPT_GAP).into()).await;
    }
    live.handle.write(body)?;
    tokio::time::sleep(SUBMIT_DELAY).await;
    // codex는 콘솔에서 빠르게 들어온 글을 붙여넣기로 보고 뒤따르는 Enter를 줄바꿈으로 받는다. End 키가 그 판단을 끝낸다.
    if live.harness == Some(Harness::Codex) {
        live.handle.write(b"\x1b[F")?;
        tokio::time::sleep(SUBMIT_DELAY).await;
    }
    let r = live.handle.write(b"\r");
    *last = Some(Instant::now());
    r
}

/// 도는 세션에 프롬프트를 보낸다(`agent send` 등 core 안에서 부르는 길).
pub async fn send_prompt(core: &Core, session_id: &str, text: &str) -> Result<(), CoreError> {
    check_sid(session_id)?;
    let hub = hub_of(core).ok_or_else(|| CoreError::failed("세션 상태가 없다"))?;
    let live = live_of(&hub, session_id)?;
    send_prompt_live(&live, text).await
}

// ─── 목록 ───

async fn list_items(core: &Core, hub: &Hub, ws: &str) -> Result<Vec<SessionListItem>, CoreError> {
    let metas = list::filter_and_sort(workspace_store::list_sessions(core.paths(), ws)?);
    let ws_path = workspace_path(core, ws);
    let pins = core.settings().experimental_coordinator;
    Ok(list::tree_order(&metas)
        .into_iter()
        .map(|mut m| {
            // 실험 기능이 꺼져 있으면 두 화면에서 고정된 세션이 없는 것과 같다. 기록은 남긴다(spec/02 2.2절).
            if !pins {
                m.pinned_at = None;
            }
            let live = hub.get(&m.session_id).filter(|l| !l.is_ended());
            let (running, activity, viewers, cwd) = match &live {
                Some(l) => (
                    true,
                    hub.activity_of(core, l),
                    l.viewers().len() as u32,
                    l.cwd.clone(),
                ),
                None => (
                    false,
                    SessionActivity::Idle,
                    0,
                    if m.agent_name.is_some() {
                        session_cwd(core, ws, &m)
                    } else {
                        ws_path.clone()
                    },
                ),
            };
            SessionListItem {
                meta: m,
                running,
                activity,
                cwd: ergane_platform::path::stored(&cwd),
                viewers,
            }
        })
        .collect())
}

// ─── 기동·복구 ───

/// 소켓을 열기 전에 `closedAt`이 없는 세션을 모두 닫힌 것으로 기록한다(`closedAt` = 뜬 시각, spec/03 2.3절).
/// 완료된 턴 따라잡기는 소켓을 연 뒤 `transcript::catch_up`이 한다.
pub async fn recover(core: &Core) -> Result<(), CoreError> {
    let started = now_iso();
    let Ok(rd) = std::fs::read_dir(core.paths().workspaces_dir()) else {
        return Ok(());
    };
    let mut first_err = None;
    for e in rd.flatten() {
        let ws = e.file_name().to_string_lossy().into_owned();
        if ws.starts_with('.') || !workspace_store::exists(core.paths(), &ws) {
            continue;
        }
        let open: Vec<SessionMeta> = match workspace_store::list_sessions(core.paths(), &ws) {
            Ok(l) => l.into_iter().filter(|m| m.closed_at.is_none()).collect(),
            Err(err) => {
                tracing::error!(ws, "세션 명부를 읽지 못했다: {err}");
                first_err.get_or_insert(CoreError::new(
                    err.kind,
                    format!(
                        "워크스페이스 {ws}의 workspace.json을 읽지 못했다: {}",
                        err.message
                    ),
                ));
                continue;
            }
        };
        if open.is_empty() {
            continue;
        }
        // 앞 core가 죽어 화면만 사라진 대화는 하니스 서버에서 아직 돌 수 있다.
        for m in &open {
            let Some(key) = ServerKey::of(m) else {
                continue;
            };
            if let Some(id) = &m.model_session_id {
                chat_server::interrupt(core, &key, id).await;
            }
            if key.harness == Harness::Opencode {
                unlink_opencode_chat(core, &ws, &m.session_id);
            }
        }
        let at = started.clone();
        let r = workspace_store::mutate(core, &ws, move |doc, now| {
            for m in &open {
                doc.update_session(
                    &m.session_id,
                    &SessionPatch {
                        closed_at: Some(Some(at.clone())),
                        ..Default::default()
                    },
                    now,
                )?;
            }
            Ok(())
        })
        .await;
        if let Err(err) = r {
            tracing::error!(ws, "closedAt을 채우지 못했다: {err}");
            first_err.get_or_insert(err);
        }
    }
    first_err.map_or(Ok(()), Err)
}

// ─── 모듈 사이 구현 ───

struct Service(Arc<Hub>);

impl RunningSessions for Service {
    fn list(&self) -> Vec<RunningSession> {
        self.0
            .all()
            .into_iter()
            .filter(|l| !l.is_ended())
            .map(|l| RunningSession {
                workspace_id: l.ws.clone(),
                session_id: l.sid.clone(),
            })
            .collect()
    }
}

impl ViewerLookup for Service {
    fn viewers(&self, session_id: &str) -> Vec<HostId> {
        self.0
            .get(session_id)
            .map(|l| l.viewers())
            .unwrap_or_default()
    }
}

impl SessionLifecycle for Service {
    fn create(
        &self,
        core: Core,
        req: NewSession,
    ) -> BoxFuture<'static, Result<CreatedSession, CoreError>> {
        let hub = self.0.clone();
        Box::pin(async move {
            let sid = uuid::Uuid::new_v4().to_string();
            let size = req
                .size
                .or_else(|| {
                    req.parent_session_id
                        .as_deref()
                        .and_then(|p| hub.get(p))
                        .map(|l| l.handle.size())
                })
                .unwrap_or(DEFAULT_SIZE);
            check_size(size.0, size.1)?;
            let mut init = session_init(
                &sid,
                req.harness,
                req.kind,
                req.shell.clone(),
                req.title.clone(),
            );
            init.parent_session_id = req.parent_session_id.clone();
            init.agent_name = req.agent_name.clone();
            init.agent_role = req.agent_role;
            init.isolated = req.isolated;
            init.sub_model = req.model.clone();
            init.sub_effort = req.effort.clone();
            init.launch_args = req.launch_args.clone();
            let spec = CreateSpec {
                ws: req.workspace_id.clone(),
                desktop: has_desktop(&core, &req.open_tab_hosts),
                init,
                cwd: req.cwd.clone(),
                prompt: req.prompt.clone(),
                files: vec![],
                size,
            };
            let hub2 = hub.clone();
            let core2 = core.clone();
            let live = core
                .queues()
                .session(&sid)
                .run(|| async move {
                    let live = create_in_lane(&core2, &hub2, spec).await?;
                    reserve_viewers(&core2, &hub2, &live, &req.open_tab_hosts);
                    Ok::<_, CoreError>(live)
                })
                .await??;
            let msid = live.model_session_id.lock().expect("msid").clone();
            Ok(CreatedSession {
                session_id: sid,
                model_session_id: msid,
            })
        })
    }

    fn reopen(
        &self,
        core: Core,
        session_id: String,
        prompt: String,
        open_tab_hosts: Vec<HostId>,
    ) -> BoxFuture<'static, Result<Reopened, CoreError>> {
        let hub = self.0.clone();
        Box::pin(async move {
            let lane = core.queues().session(&session_id);
            lane.run(|| async {
                if hub.get(&session_id).is_some_and(|l| !l.is_ended()) {
                    return Ok(Reopened::Running);
                }
                let (ws, meta) = hub.locate(&core, &session_id)?;
                let desktop = has_desktop(&core, &open_tab_hosts);
                let size = meta
                    .parent_session_id
                    .as_deref()
                    .and_then(|p| hub.get(p))
                    .map_or(DEFAULT_SIZE, |l| l.handle.size());
                let (live, continued) =
                    resume_in_lane(&core, &hub, &ws, &meta, desktop, size, Some(prompt)).await?;
                reserve_viewers(&core, &hub, &live, &open_tab_hosts);
                Ok(if continued {
                    Reopened::Continued
                } else {
                    Reopened::Fresh
                })
            })
            .await?
        })
    }

    fn close(&self, core: Core, session_id: String) -> BoxFuture<'static, Result<(), CoreError>> {
        let hub = self.0.clone();
        Box::pin(async move {
            let lane = core.queues().session(&session_id);
            lane.run(|| async {
                if let Some(l) = hub.get(&session_id) {
                    end_session(&core, &hub, &l, None).await;
                }
            })
            .await
        })
    }

    fn close_in_lane(
        &self,
        core: Core,
        session_id: String,
    ) -> BoxFuture<'static, Result<(), CoreError>> {
        let hub = self.0.clone();
        Box::pin(async move {
            if let Some(l) = hub.get(&session_id) {
                end_session(&core, &hub, &l, None).await;
            }
            Ok(())
        })
    }

    fn reserve_viewers(&self, core: Core, session_id: String, hosts: Vec<HostId>) {
        if let Some(l) = self.0.get(&session_id) {
            reserve_viewers(&core, &self.0, &l, &hosts);
        }
    }

    fn size_of(&self, session_id: &str) -> Option<(u16, u16)> {
        self.0.get(session_id).map(|l| l.handle.size())
    }
}

// ─── 등록 ───

pub fn register(r: &mut Registry) {
    let hub = Arc::new(Hub::new());
    let svc = Arc::new(Service(hub.clone()));
    r.provide_running_sessions(svc.clone());
    r.provide_viewer_lookup(svc.clone());
    r.provide_session_lifecycle(svc);
    crate::harness_name::wire(r, &hub);
    crate::capture::wire(r, &hub);
    crate::board::wire(r, &hub);

    // 소켓을 열기 전: core에 묶고 활동 감시를 띄운다.
    let h = hub.clone();
    r.on_startup(move |core: Core| {
        let hub = h.clone();
        async move {
            {
                let mut hubs = HUBS.lock().expect("hubs");
                hubs.retain(|_, w| w.upgrade().is_some());
                hubs.insert(key(&core), Arc::downgrade(&hub));
            }
            let weak = core.downgrade();
            let hub2 = hub.clone();
            tokio::spawn(async move {
                loop {
                    tokio::time::sleep(ACTIVITY_TICK).await;
                    let Some(core) = weak.upgrade() else { return };
                    if core.is_closing() {
                        return;
                    }
                    let lives = hub2.all();
                    crate::capture::watch_codex_failures(&core, &lives).await;
                    crate::capture::watch_agy_cancels(&core, &lives).await;
                    crate::capture::watch_hermes_failures(&core, &lives).await;
                    hub2.refresh_activity(&core, &lives);
                }
            });
            Ok(())
        }
    });

    let h = hub.clone();
    r.handle::<methods::SessionCreate, _, _>(move |ctx, p| {
        let hub = h.clone();
        async move {
            let host = host_of(&ctx)?;
            check_size(p.cols, p.rows)?;
            let core = ctx.core.clone();
            let harness = match p.kind {
                SessionKind::Cli => Some(
                    p.harness
                        .ok_or_else(|| CoreError::invalid("kind: 'cli'면 harness가 있어야 한다"))?,
                ),
                SessionKind::Shell => None,
            };
            let (entries, ids) =
                workspace_store::set_workspaces(&core, vec![p.workspace_path.clone()], vec![])
                    .await;
            if let Some(e) = entries.into_iter().find_map(|e| e.error) {
                return Err(CoreError::new(e.kind, e.message));
            }
            let ws = ids
                .into_iter()
                .next()
                .ok_or_else(|| CoreError::failed("워크스페이스를 정하지 못했다"))?;
            let sid = uuid::Uuid::new_v4().to_string();
            let mut init = session_init(&sid, harness, p.kind, p.shell.clone(), p.title.clone());
            init.sub_model = p.model.clone();
            init.sub_effort = p.effort.clone();
            let spec = CreateSpec {
                cwd: workspace_path(&core, &ws),
                ws,
                desktop: has_desktop(&core, std::slice::from_ref(&host)),
                init,
                prompt: p.prompt.clone(),
                files: p.files.clone().unwrap_or_default(),
                size: (p.cols, p.rows),
            };
            let lane = core.queues().session(&sid);
            lane.run(|| async {
                let desktop = desktop_for_remote(&core, &host)?;
                let live = create_in_lane(&core, &hub, spec).await?;
                reserve_viewers(&core, &hub, &live, &desktop);
                let r = attach_and_reply(&ctx, &live, &host, (p.cols, p.rows), |snapshot, _| {
                    SessionCreateResult {
                        session_id: sid.clone(),
                        snapshot,
                    }
                });
                let r = match r {
                    Ok(r) => r,
                    Err(e) => {
                        end_if_unviewed(&core, &hub, &live).await;
                        return Err(e);
                    }
                };
                drop_if_gone(&core, &hub, &live, &host).await;
                Ok(r)
            })
            .await?
        }
    });

    let h = hub.clone();
    r.handle::<methods::SessionOpen, _, _>(move |ctx, p| {
        let hub = h.clone();
        async move {
            let host = host_of(&ctx)?;
            check_sid(&p.session_id)?;
            check_size(p.cols, p.rows)?;
            let core = ctx.core.clone();
            let sid = p.session_id.clone();
            let lane = core.queues().session(&sid);
            lane.run(|| async {
                if core.paths().trash_session_dir(&sid).exists() {
                    return Err(deleting(&sid));
                }
                let (live, spawned) = match hub.get(&sid).filter(|l| !l.is_ended()) {
                    Some(l) => (l, false),
                    None if p.resume == Some(false) => {
                        return Ok(SessionOpenResult {
                            snapshot: Snapshot {
                                seq: 0,
                                data_base64: String::new(),
                            },
                            cols: p.cols,
                            rows: p.rows,
                            running: false,
                        });
                    }
                    None => {
                        let (ws, meta) = hub.locate(&core, &sid)?;
                        let desktop = desktop_for_remote(&core, &host)?;
                        let on_desktop = has_desktop(&core, std::slice::from_ref(&host));
                        let size = (p.cols, p.rows);
                        let (l, _) =
                            resume_in_lane(&core, &hub, &ws, &meta, on_desktop, size, None).await?;
                        reserve_viewers(&core, &hub, &l, &desktop);
                        (l, true)
                    }
                };
                let r = attach_and_reply(&ctx, &live, &host, (p.cols, p.rows), |snapshot, size| {
                    SessionOpenResult {
                        snapshot,
                        cols: size.0,
                        rows: size.1,
                        running: true,
                    }
                });
                let r = match r {
                    Ok(r) => r,
                    Err(e) => {
                        if spawned {
                            end_if_unviewed(&core, &hub, &live).await;
                        }
                        return Err(e);
                    }
                };
                drop_if_gone(&core, &hub, &live, &host).await;
                Ok(r)
            })
            .await?
        }
    });

    let h = hub.clone();
    r.handle::<methods::SessionDetach, _, _>(move |ctx, p| {
        let hub = h.clone();
        async move {
            let host = host_of(&ctx)?;
            check_sid(&p.session_id)?;
            let core = ctx.core.clone();
            let lane = core.queues().session(&p.session_id);
            let ended = lane
                .run(|| async {
                    match hub.get(&p.session_id) {
                        Some(l) => detach_in_lane(&core, &hub, &l, &host, true).await,
                        None => false,
                    }
                })
                .await?;
            Ok(SessionDetachResult { ended })
        }
    });

    let h = hub.clone();
    r.handle_session_ordered::<methods::SessionInput, _, _, _>(
        |p| p.session_id.clone(),
        move |ctx, p| {
            let hub = h.clone();
            async move {
                let host = host_of(&ctx)?;
                check_sid(&p.session_id)?;
                let live = live_of(&hub, &p.session_id)?;
                let data = B64
                    .decode(&p.data_base64)
                    .map_err(|e| CoreError::invalid(format!("dataBase64를 읽지 못했다: {e}")))?;
                live.handle.write(&data)?;
                let mut out = live.out.lock().expect("out");
                let resize = out.touch(&host, None);
                live.apply_resize(&ctx.core, &mut out, resize);
                Ok(Empty {})
            }
        },
    );

    let h = hub.clone();
    r.handle_session_ordered::<methods::SessionResize, _, _, _>(
        |p| p.session_id.clone(),
        move |ctx, p| {
            let hub = h.clone();
            async move {
                let host = host_of(&ctx)?;
                check_sid(&p.session_id)?;
                check_size(p.cols, p.rows)?;
                let live = live_of(&hub, &p.session_id)?;
                let mut out = live.out.lock().expect("out");
                let resize = out.resize(&host, (p.cols, p.rows));
                live.answer_size(&ctx.core, &mut out, &host, resize);
                Ok(Empty {})
            }
        },
    );

    let h = hub.clone();
    r.handle_session_ordered::<methods::SessionFocus, _, _, _>(
        |p| p.session_id.clone(),
        move |ctx, p| {
            let hub = h.clone();
            async move {
                let host = host_of(&ctx)?;
                check_sid(&p.session_id)?;
                check_size(p.cols, p.rows)?;
                let core = ctx.core.clone();
                let lane = core.queues().session(&p.session_id);
                lane.run(|| async {
                    let live = live_of(&hub, &p.session_id)?;
                    {
                        let mut out = live.out.lock().expect("out");
                        let resize = out.touch(&host, Some((p.cols, p.rows)));
                        live.answer_size(&core, &mut out, &host, resize);
                    }
                    let patch = SessionPatch {
                        last_opened_at: Some(now_iso()),
                        ..Default::default()
                    };
                    workspace_store::update_session(&core, &live.ws, &live.sid, patch).await?;
                    hub.refresh_activity(&core, std::slice::from_ref(&live));
                    Ok(Empty {})
                })
                .await?
            }
        },
    );

    let h = hub.clone();
    r.handle_session_ordered::<methods::SessionSendPrompt, _, _, _>(
        |p| prompt_lane(&p.session_id),
        move |_ctx, p| {
            let hub = h.clone();
            async move {
                check_sid(&p.session_id)?;
                let live = live_of(&hub, &p.session_id)?;
                send_prompt_live(&live, &p.text).await?;
                Ok(Empty {})
            }
        },
    );

    let h = hub.clone();
    r.handle::<methods::SessionClosePlan, _, _>(move |ctx, p| {
        let hub = h.clone();
        async move {
            let host = host_of(&ctx)?;
            check_sid(&p.session_id)?;
            Ok(match hub.get(&p.session_id).filter(|l| !l.is_ended()) {
                None => SessionClosePlanResult {
                    working: false,
                    other_viewers: 0,
                },
                Some(l) => SessionClosePlanResult {
                    working: hub.activity_of(&ctx.core, &l) == SessionActivity::Running,
                    other_viewers: l.out.lock().expect("out").others(&host),
                },
            })
        }
    });

    let h = hub.clone();
    r.handle::<methods::SessionEnd, _, _>(move |ctx, p| {
        let hub = h.clone();
        async move {
            host_of(&ctx)?;
            check_sid(&p.session_id)?;
            let core = ctx.core.clone();
            let lane = core.queues().session(&p.session_id);
            lane.run(|| async {
                if let Some(l) = hub.get(&p.session_id).filter(|l| !l.is_ended()) {
                    // 끝난 화면이 남지 않게 이 기기의 탭을 먼저 닫는다. 다른 기기의 탭은 그 기기의 화면이 정한다.
                    for h in core.hosts().iter().filter(|h| !h.remote) {
                        core.emit_to(
                            &h.host_id,
                            Event::SessionCloseTab(SessionRef {
                                session_id: p.session_id.clone(),
                            }),
                        );
                    }
                    end_session(&core, &hub, &l, None).await;
                }
            })
            .await?;
            Ok(Empty {})
        }
    });

    let h = hub.clone();
    r.handle::<methods::SessionRename, _, _>(move |ctx, p| {
        let hub = h.clone();
        async move {
            check_sid(&p.session_id)?;
            if p.title.trim().is_empty() {
                return Err(
                    CoreError::invalid("빈 이름은 저장하지 않는다").with_text("rename.empty", [])
                );
            }
            let (ws, _) = hub.locate(&ctx.core, &p.session_id)?;
            crate::harness_name::rename(&ctx.core, &hub, &ws, &p.session_id, &p.title).await?;
            Ok(Empty {})
        }
    });

    let h = hub.clone();
    r.handle::<methods::SessionSetPinned, _, _>(move |ctx, p| {
        let hub = h.clone();
        async move {
            check_sid(&p.session_id)?;
            let (ws, _) = hub.locate(&ctx.core, &p.session_id)?;
            set_pinned(&ctx.core, &ws, &p.session_id, p.pinned).await?;
            Ok(Empty {})
        }
    });

    let h = hub.clone();
    r.handle::<methods::SessionList, _, _>(move |ctx, p| {
        let hub = h.clone();
        async move {
            if !crate::workspace_id::is_safe_segment(&p.workspace_id) {
                return Err(CoreError::invalid("워크스페이스 ID가 잘못됐다"));
            }
            list_items(&ctx.core, &hub, &p.workspace_id).await
        }
    });

    // 화면 연결이 끊기면 그 화면이 보던 세션 모두에 `detach`와 같이 한다(spec/03 7.4절).
    let h = hub.clone();
    r.on_host_detached(move |core, host| {
        let hub = h.clone();
        async move {
            let mut set = tokio::task::JoinSet::new();
            for live in hub.all() {
                if !live.out.lock().expect("out").involves(&host) {
                    continue;
                }
                let (core, hub, host) = (core.clone(), hub.clone(), host.clone());
                set.spawn(async move {
                    let sid = live.sid.clone();
                    let _ = core
                        .queues()
                        .session(&sid)
                        .run(|| detach_in_lane(&core, &hub, &live, &host, false))
                        .await;
                });
            }
            while set.join_next().await.is_some() {}
        }
    });

    // 보낼 줄이 넘친 화면: 그 화면이 보는 세션마다 `session.resync`(spec/03 7.3절).
    let h = hub.clone();
    r.on_host_overflow(move |core, host, _epoch| {
        let hub = h.clone();
        async move {
            for live in hub.all() {
                if live.out.lock().expect("out").is_viewer(&host) {
                    core.emit_to(
                        &host,
                        Event::SessionResync(SessionRef {
                            session_id: live.sid.clone(),
                        }),
                    );
                }
            }
            Ok(())
        }
    });

    // 내려갈 때 도는 PTY를 모두 끝낸다(턴 기록·closedAt 포함, spec/03 2.1절).
    let h = hub.clone();
    r.on_shutdown(move |core, _reason| {
        let hub = h.clone();
        async move {
            let mut set = tokio::task::JoinSet::new();
            for live in hub.all() {
                let (core, hub) = (core.clone(), hub.clone());
                set.spawn(async move {
                    let sid = live.sid.clone();
                    let _ = core
                        .queues()
                        .session(&sid)
                        .run(|| end_session(&core, &hub, &live, None))
                        .await;
                });
            }
            while set.join_next().await.is_some() {}
            crate::refine::wait_closed().await;
            opencode::stop_on_close(&core).await;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contracts::fake::FakePtyHandle;

    // 잡는 결함: 화면이 준비되기 전에 붙여넣은 긴 첫 지시가 입력 칸에 남고 전송되지 않는다. 이미 시작한 턴에 Enter를 또 보낸다.
    // 기존 시험이 못 잡는 이유: 첫 지시는 늘 실행 인자였다.
    // 기대값 출처: spec/03 15.4절.
    // 경우: 턴 신호 없음 → Enter 한 번 더, 신호 옴 → 더 보내지 않음.
    #[tokio::test]
    async fn enter_is_sent_once_more_only_when_no_turn_starts() {
        let home = tempfile::tempdir_in(ergane_platform::testing::short_tmp()).unwrap();
        let core = Core::start_in_process(home.path(), false).await.unwrap();
        for (starts, want) in [
            (false, "\x1b[200~지시\x1b[201~\r\r"),
            (true, "\x1b[200~지시\x1b[201~\r"),
        ] {
            let pty = Arc::new(FakePtyHandle::new(80, 24));
            pty.emit(b"\x1b[?2004h");
            let init = LiveInit {
                ws: "w".into(),
                sid: "s".into(),
                harness: Some(Harness::Claude),
                parent: None,
                cwd: "/proj".into(),
                handle: pty.clone(),
                after_start: None,
                agy_csrf_token: None,
                model_session_id: None,
                server: None,
            };
            let live = Live::new(init, core.reserve_spawn().unwrap().commit().0);
            send_first_prompt(&live, "지시", Duration::from_millis(300), || starts)
                .await
                .unwrap();
            assert_eq!(String::from_utf8(pty.written()).unwrap(), want);
        }
    }
}
