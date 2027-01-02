//! 모듈 사이 약속. 구현하는 작업과 쓰는 작업이 다른 배치라 trait으로 끊고, 시험용 가짜(`fake`)를 함께 둔다.
//!
//! 구현은 `Registry::provide_*`로 넘기고 `Core`의 같은 이름 함수로 꺼내 쓴다. 아무도 넘기지 않은 자리는
//! core가 뜰 때 `fake`의 빈 구현으로 채운다.
//!
//! 호출 방향과 잠금: 쓰기 줄은 세션 → 워크스페이스 → (기억 | 모델표 | 설정) 순으로만 잡는다(`queues`).
//! 훅 처리(B3-2)는 세션 줄을 놓은 뒤 `TurnEvents`를 부른다. `TurnEvents`(B2-2)는 턴 덧붙이기에만 워크스페이스 줄을
//! 잡고, 줄을 놓은 뒤 `CompactionTrigger::check`를 부른다. `check`(B3-3)는 압축을 새 작업으로 띄우고 기다리지 않는다.
//! 어떤 구현도 자기를 부른 쪽이 쥔 줄을 다시 잡지 않는다.
//!
//! 세션 삭제의 줄 순서(B4-1): 1~6단계는 그 세션 줄 하나만 쥐고 `SessionLifecycle::close_in_lane`으로 끝낸다.
//! 세션 줄을 놓은 뒤 7단계에서 서브를 하나씩 `SubagentOps::cleanup`으로 정리한다(서브마다 자기 세션 줄을 잡는다 —
//! 세션 줄 둘을 겹쳐 쥐지 않는다). 마지막으로 워크스페이스 줄에서 메타를 지운다.
//!
//! 서비스 구현은 `Core`를 강하게 쥐지 않는다(`Core → 서비스 → Core` 순환). 오래 쥘 참조는 `WeakCore`다.
//!
//! 출력 넘침과 재개(B3-2, spec/03 7.3절):
//! 1. 화면 하나의 보낼 줄이 4MiB를 넘으면 core가 쌓인 `session.output`을 버리고 넘침 세대 `epoch`를 매긴 뒤
//!    `Registry::on_host_overflow` 처리기(등록자 하나)를 한 번 부른다. 처리기는 그 화면이 보는 세션마다 `session.resync`를
//!    넣고 `Ok`를 돌려준다. 실패하면 core가 그 연결을 닫는다.
//! 2. 넘친 동안의 `session.output`은 버린다. `session.resync`가 쓰였다는 것만으로는 풀지 않는다.
//! 3. 화면이 `session.open`으로 다시 열면, 그 처리기는 스냅숏을 뜨기 전에 `Core::host_overflow_epoch`로 세대를 읽고,
//!    스냅숏(`seq = N`)을 뜨는 일부터 `Core::reply_snapshot_and_resume(ctx, epoch, 결과)`까지를 그 세션의 출력 보내기와
//!    같은 잠금으로 직렬화한다. 이 호출이 답 넣기와 출력 재개를 같은 Outbox 잠금 안에서 하므로, 뒤에 보내는 `seq > N`
//!    출력은 버려지지 않는다. 세대가 다르면(앞 넘침의 늦은 완료) 답만 넣고 풀지 않는다.
//! 4. 화면은 resync를 받은 세션의 출력을 그 세션의 스냅숏 답을 받기 전까지 버린다(다른 세션의 스냅숏 답으로 먼저 풀린
//!    출력이 섞여 올 수 있다).

pub mod fake;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

use ergane_platform::env::Program;

use tokio::process::Command;
use tokio::sync::MutexGuard;

use crate::core::{Core, HostId};
use crate::error::CoreError;
use crate::harness::Harness;
use crate::registry::BoxFuture;
use crate::types::{AgentRole, SessionKind};

// ─── PTY (B3-1 구현, B3-2 사용) ───

/// PTY 하나를 띄울 계획. macOS는 `/bin/zsh -lc "exec <program> <args>"`로, Windows는 실행 파일을 바로 띄운다.
#[derive(Debug, Clone, PartialEq)]
pub struct SpawnPlan {
    /// 실행 파일 절대 경로(셸 세션이면 셸).
    pub program: PathBuf,
    pub args: Vec<String>,
    /// 자식 환경 전체(이 값으로 환경을 비우고 채운다).
    pub env: BTreeMap<String, String>,
    pub cwd: PathBuf,
    pub cols: u16,
    pub rows: u16,
    pub kind: SessionKind,
    /// `replay.log`·`replay-size.json`을 쓸 세션 폴더.
    pub replay_dir: PathBuf,
}

/// PTY 출력 한 덩어리. 제어 문자열·UTF-8이 끝난 자리에서 끊긴 단위다. `seq`는 세션마다 1부터 1씩 는다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutputChunk {
    pub seq: u64,
    pub data: Vec<u8>,
}

/// 가상 터미널 직렬화. `seq`는 이 내용에 반영된 마지막 덩어리 번호(아직 출력이 없으면 0)다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PtySnapshot {
    pub seq: u64,
    pub data: Vec<u8>,
}

/// 출력 구독 하나에 쌓일 수 있는 덩어리 수. 넘으면 그 구독은 끊기고 받는 쪽은 `Lagged`를 받는다.
pub const SUBSCRIPTION_CHUNKS: usize = 1024;

/// 구독에서 받는 것.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SubscriptionEvent {
    Chunk(OutputChunk),
    /// 받는 쪽이 느려 덩어리를 놓쳤다. 이 구독은 끝났다. 화면은 `session.resync`로 다시 붙어야 한다.
    Lagged,
    /// 프로세스가 끝나 더 오지 않는다.
    Closed,
}

/// 출력 구독의 보내는 쪽(PtyHost 구현이 쥔다).
pub struct OutputSender {
    tx: tokio::sync::mpsc::Sender<OutputChunk>,
    lagged: Arc<std::sync::atomic::AtomicBool>,
}

impl OutputSender {
    /// 덩어리를 넣는다. 받는 쪽이 꽉 찼거나 닫혔으면 거짓이고, 이 보내는 쪽은 버린다(꽉 찬 경우 받는 쪽은 `Lagged`를 받는다).
    pub fn send(&self, chunk: OutputChunk) -> bool {
        match self.tx.try_send(chunk) {
            Ok(()) => true,
            Err(tokio::sync::mpsc::error::TrySendError::Full(_)) => {
                self.lagged.store(true, std::sync::atomic::Ordering::SeqCst);
                false
            }
            Err(tokio::sync::mpsc::error::TrySendError::Closed(_)) => false,
        }
    }
}

/// 출력 구독의 받는 쪽.
pub struct OutputSubscription {
    rx: tokio::sync::mpsc::Receiver<OutputChunk>,
    lagged: Arc<std::sync::atomic::AtomicBool>,
}

impl OutputSubscription {
    /// `cap`개까지 쌓이는 구독 한 쌍.
    pub fn channel(cap: usize) -> (OutputSender, OutputSubscription) {
        let (tx, rx) = tokio::sync::mpsc::channel(cap);
        let lagged = Arc::new(std::sync::atomic::AtomicBool::new(false));
        (
            OutputSender {
                tx,
                lagged: lagged.clone(),
            },
            OutputSubscription { rx, lagged },
        )
    }

    pub async fn recv(&mut self) -> SubscriptionEvent {
        match self.rx.recv().await {
            Some(c) => SubscriptionEvent::Chunk(c),
            None if self.lagged.load(std::sync::atomic::Ordering::SeqCst) => {
                SubscriptionEvent::Lagged
            }
            None => SubscriptionEvent::Closed,
        }
    }
}

/// 하니스 프로세스 종료. 신호로 끝났으면 128 + 신호 번호다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExitInfo {
    pub code: i32,
}

/// PTY 프로세스와 가상 터미널만 다룬다. 붙은 화면·크기 주인은 모른다(그것은 B3-2 `views`).
pub trait PtyHost: Send + Sync {
    fn spawn(&self, plan: SpawnPlan) -> Result<Arc<dyn PtyHandle>, CoreError>;
    /// 이 인자들을 명령줄 하나에 다 넘길 수 있는가(spec/03 15.4절).
    fn fits(&self, _program: &Program, _args: &[String]) -> bool {
        true
    }
    /// 끝난 세션의 지금 화면 한 장(`replay.log`를 재생, `agent read --screen`용).
    fn screen_text_from_replay(&self, replay_dir: &Path) -> Result<String, CoreError>;
}

pub trait PtyHandle: Send + Sync {
    fn pid(&self) -> u32;
    fn write(&self, data: &[u8]) -> Result<(), CoreError>;
    fn resize(&self, cols: u16, rows: u16) -> Result<(), CoreError>;
    fn size(&self) -> (u16, u16);
    fn snapshot(&self) -> PtySnapshot;
    /// `seq > from_seq`인 덩어리를 받는다(아직 들고 있는 지난 덩어리부터). 그 사이를 더는 들고 있지 않으면 `failed`다.
    /// 받는 쪽에는 `SUBSCRIPTION_CHUNKS`개까지 쌓이고, 넘치면 그 구독만 끊겨 `Lagged`를 받는다. 프로세스가 끝나면 `Closed`.
    fn subscribe(&self, from_seq: u64) -> Result<OutputSubscription, CoreError>;
    /// `replay.log`를 닫고 디스크에 다 쓸 때까지 기다린다. 그 뒤의 출력은 가상 터미널·구독에만 간다.
    /// 끝내는 순서(spec/03 7.4절): 진행 중인 턴 기록 → `close_replay` → `terminate`.
    fn close_replay(&self) -> BoxFuture<'static, Result<(), CoreError>>;
    /// 끝내 달라고 알리고(macOS는 SIGTERM, Windows는 콘솔 닫기) 3초 뒤 강제로 끝낸다. 회수까지. `close_replay` 뒤에 부른다.
    fn terminate(&self) -> BoxFuture<'static, ExitInfo>;
    fn wait(&self) -> BoxFuture<'static, ExitInfo>;
    /// 지금 화면 글자.
    fn screen_text(&self) -> String;
    /// 마지막 출력 시각(세션 활동 판정의 재료).
    fn last_output_at(&self) -> Option<SystemTime>;
}

// ─── 턴 기록 (B2-2 구현, B3-2 사용) ───

/// 턴 기록 대상 세션.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TurnTarget {
    pub workspace_id: String,
    pub session_id: String,
    pub harness: Harness,
    pub model_session_id: Option<String>,
    /// 서브면 부모. 서브의 턴은 세션 폴더에 쌓이고 압축·회전하지 않는다.
    pub parent_session_id: Option<String>,
    pub cwd: PathBuf,
}

/// 종료 훅 신호(`turn-signal.json`의 내용).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TurnSignal {
    pub event: String,
    pub transcript_path: Option<PathBuf>,
    pub complete: bool,
    /// 이 신호가 닫는 턴의 세대: 훅 처리(B3-2 `capture`)가 이 종료 신호를 받은 순간 `TurnEvents::current_generation`으로
    /// 읽은 값. 있으면 `turn_ended`는 이 세대로 '완료'를 판정한다(늦게 처리된 앞 턴의 신호가 다음 턴을 닫지 않게).
    /// 없으면 받은 순간의 세대로 판정한다.
    pub start_generation: Option<u64>,
}

pub trait TurnEvents: Send + Sync {
    /// 턴 시작 표시(`UserPromptSubmit`·`PreInvocation`).
    fn turn_started(
        &self,
        core: Core,
        target: TurnTarget,
    ) -> BoxFuture<'static, Result<(), CoreError>>;
    /// 턴 종료 신호 → transcript 읽기(0·150·500·1500ms) → 턴 기록.
    fn turn_ended(
        &self,
        core: Core,
        target: TurnTarget,
        signal: TurnSignal,
    ) -> BoxFuture<'static, Result<(), CoreError>>;
    /// 세션 끝: 미완 꼬리 기록.
    fn session_ended(
        &self,
        core: Core,
        target: TurnTarget,
    ) -> BoxFuture<'static, Result<(), CoreError>>;
    /// 그 세션의 지금 턴 세대(턴 세대의 원본은 턴 기록이다). 훅 처리가 종료 신호를 받은 순간 읽어
    /// `TurnSignal::start_generation`에 싣는다. 세대를 모르면 `None`.
    fn current_generation(&self, _session_id: &str) -> Option<u64> {
        None
    }
}

// ─── 압축 (B3-3 구현, B2-2 사용) ───

pub trait CompactionTrigger: Send + Sync {
    /// 턴을 덧붙인 뒤 부른다. 압축이 필요하면 새 작업으로 띄우고 기다리지 않는다.
    fn check(&self, core: Core, workspace_id: String);
}

// ─── 서브 (B4-1 구현·사용) ───

pub trait SubagentOps: Send + Sync {
    /// 서브 하나와 그 아래 서브를 정리한다(spec/02 4.13절). 정리가 끝까지 가면 정리한 순서대로 영수증을, 멈추면 영수증 글을 담은 오류를 돌려준다. 그 서브의 세션 줄을 구현이 잡는다. 부른 쪽은 세션 줄을 쥐지 않은 채 부른다
    /// (메인 삭제는 메인 세션 줄을 놓은 뒤 서브마다 부른다 — 모듈 머리말의 삭제 줄 순서).
    fn cleanup(
        &self,
        core: Core,
        workspace_id: String,
        session_id: String,
    ) -> BoxFuture<'static, Result<Vec<crate::protocol::SubReceipt>, CoreError>>;
    /// 메인 세션이 직접 띄운 서브 id 목록.
    fn subs_of(
        &self,
        core: Core,
        workspace_id: String,
        main_session_id: String,
    ) -> BoxFuture<'static, Result<Vec<String>, CoreError>>;
}

// ─── 도는 세션 (B3-2 구현, `core.replace`·`hello` 사용) ───

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunningSession {
    pub workspace_id: String,
    pub session_id: String,
}

pub trait RunningSessions: Send + Sync {
    /// 도는 세션 목록(세션 목록 화면용). 수는 `Core::session_count`가 센다(`SpawnReservation::commit`).
    fn list(&self) -> Vec<RunningSession>;
}

// ─── 사용량 (B2-5 구현, B3-3 사용) ───

pub trait UsageView: Send + Sync {
    /// spec/03 8.3절: 5시간·주간 창 중 사용률 100% 이상이고 회복 시각이 아직 오지 않은 창이 있으면 참.
    /// 회복 시각이 없으면 다음 조회 전까지 참. 스냅샷이 없거나 조회하지 못했으면 거짓.
    fn is_exhausted(&self, harness: Harness, now: SystemTime) -> bool;

    /// codex 로그인 파일을 쓰는 자리. 사용량 조회의 codex 갱신과 같은 줄에 선다(spec/02 5절: 갱신 중인 같은 CLI에 갱신을
    /// 더 띄우지 않는다). 줄을 잡은 뒤에도 `expiring`이면 `command`의 codex로 `codex_home`(만료를 확인한 홈)의 로그인을
    /// 갱신한다. 돌려준 것을 쥔 동안은 갱신이 돌지 않는다. 사용량 조회가 없으면 줄도 갱신도 없다.
    fn codex_login<'a>(
        &'a self,
        _version: &'a str,
        _codex_home: &'a Path,
        _expiring: &'a (dyn Fn() -> bool + Send + Sync),
        _command: BoxFuture<'a, Result<Command, CoreError>>,
    ) -> BoxFuture<'a, Option<MutexGuard<'a, ()>>> {
        Box::pin(async { None })
    }
}

// ─── 세션 명부 (B2-1 구현, 서버 사용) ───

pub trait SessionDirectory: Send + Sync {
    /// `workspace.json`의 세션 명부에 그 세션이 있는가. CLI·훅 요청의 `not-found` 판정에 쓴다.
    fn exists(
        &self,
        core: Core,
        workspace_id: String,
        session_id: String,
    ) -> BoxFuture<'static, bool>;
}

// ─── 붙은 화면 (B3-2 구현, `Core::emit_to_viewers` 사용) ───

pub trait ViewerLookup: Send + Sync {
    /// 그 세션에 붙은 화면.
    fn viewers(&self, session_id: &str) -> Vec<HostId>;
}

// ─── 세션 수명 (B3-2 `sessions` 구현, B4-1 사용) ───

/// 새 세션(`agent start`·`session new`, spec/03 7.1절).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewSession {
    pub workspace_id: String,
    pub kind: SessionKind,
    pub harness: Option<Harness>,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub title: Option<String>,
    pub prompt: Option<String>,
    /// 셸 세션의 셸.
    pub shell: Option<String>,
    /// 작업 폴더. 격리 서브면 worktree, 아니면 워크스페이스 폴더.
    pub cwd: PathBuf,
    /// 격리 서브(worktree)다.
    pub isolated: bool,
    /// 서브면 부모 세션과 발급한 이름.
    pub parent_session_id: Option<String>,
    pub agent_name: Option<String>,
    pub agent_role: Option<AgentRole>,
    /// 이 세션에만 주는 실행 인자(`--args`).
    pub launch_args: Vec<String>,
    /// PTY 크기. 없으면 구현이 정한다(부른 세션의 크기 등).
    pub size: Option<(u16, u16)>,
    /// 이 세션을 탭으로 열 화면(`session.openTab`을 받고 '붙을 화면'으로 잡힌다, spec/03 7.3절).
    pub open_tab_hosts: Vec<HostId>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreatedSession {
    pub session_id: String,
    pub model_session_id: Option<String>,
}

/// 지시와 함께 이어 연 결과.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reopened {
    /// 이미 돌고 있어 아무것도 하지 않았다. 지시도 넘기지 않았다.
    Running,
    /// 앞 대화를 이었다.
    Continued,
    /// 하니스에 앞 대화가 없어 새 대화로 열었다.
    Fresh,
}

pub trait SessionLifecycle: Send + Sync {
    /// 메타 등록 → 실행 계획 → PTY 기동(spec/03 7.1절). 기동 전에 `Core::reserve_spawn`을 잡는다.
    /// 세션 줄은 구현이 잡는다. 실패하면 등록을 되돌린다.
    fn create(
        &self,
        core: Core,
        req: NewSession,
    ) -> BoxFuture<'static, Result<CreatedSession, CoreError>>;
    /// 끝난 세션을 이어 열면서 지시를 넘기고 그 화면들에 탭을 연다(spec/03 7.2절). 세션 줄은 구현이 잡는다.
    fn reopen(
        &self,
        core: Core,
        session_id: String,
        prompt: String,
        open_tab_hosts: Vec<HostId>,
    ) -> BoxFuture<'static, Result<Reopened, CoreError>>;
    /// 도는 세션을 끝낸다(spec/03 7.4절 끝내는 순서, `closedAt`, `session.exit`·`sessions.changed`). 세션 줄을 구현이 잡는다.
    fn close(&self, core: Core, session_id: String) -> BoxFuture<'static, Result<(), CoreError>>;
    /// `close`와 같고, 부른 쪽이 그 세션 줄을 이미 쥐고 있다(삭제 1~3단계). 구현은 세션 줄을 다시 잡지 않는다.
    fn close_in_lane(
        &self,
        core: Core,
        session_id: String,
    ) -> BoxFuture<'static, Result<(), CoreError>>;
    /// 그 화면들을 세션의 '붙을 화면'으로 잡고 `session.openTab`을 보낸다(30초 안에 붙지 않고 연결도 끊기면 푼다).
    fn reserve_viewers(&self, core: Core, session_id: String, hosts: Vec<HostId>);
    /// 세션의 지금 PTY 크기. 돌지 않으면 없다.
    fn size_of(&self, session_id: &str) -> Option<(u16, u16)>;
}

// ─── 하니스 세션 이름 (B3-2 `harness_name` 구현, B2-2 사용) ───

pub trait SessionNames: Send + Sync {
    /// 턴을 기록한 뒤 하니스가 저장한 세션 이름을 다시 읽어 세션 이름에 반영한다.
    fn refresh(
        &self,
        core: Core,
        workspace_id: String,
        session_id: String,
    ) -> BoxFuture<'static, ()>;
}

#[cfg(test)]
mod tests {
    use super::*;

    // 잡는 결함(검토 11): 느린 구독자에게 출력이 끝없이 쌓이거나, 놓친 것을 알리지 않아 화면이 빈 구간을 모른 채 이어 그린다.
    #[tokio::test]
    async fn subscription_overflow_reports_lagged() {
        let (tx, mut rx) = OutputSubscription::channel(2);
        let c = |seq| OutputChunk { seq, data: vec![] };
        assert!(tx.send(c(1)));
        assert!(tx.send(c(2)));
        assert!(!tx.send(c(3)), "가득 차면 받지 않는다");
        drop(tx); // 구현은 실패한 보내는 쪽을 버린다.
        assert_eq!(rx.recv().await, SubscriptionEvent::Chunk(c(1)));
        assert_eq!(rx.recv().await, SubscriptionEvent::Chunk(c(2)));
        assert_eq!(rx.recv().await, SubscriptionEvent::Lagged);
    }
}
