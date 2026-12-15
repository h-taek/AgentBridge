//! 모듈 사이 약속. 구현하는 작업과 쓰는 작업이 다른 배치라 trait으로 끊고, 시험용 가짜(`fake`)를 함께 둔다.
//!
//! 구현은 `Registry::provide_*`로 넘기고 `Core`의 같은 이름 함수로 꺼내 쓴다. 아무도 넘기지 않은 자리는
//! core가 뜰 때 `fake`의 빈 구현으로 채운다.
//!
//! 호출 방향과 잠금: 쓰기 줄은 세션 → 워크스페이스 → (기억 | 모델표 | 설정) 순으로만 잡는다(`queues`).
//! 훅 처리(B3-2)는 세션 줄을 놓은 뒤 `TurnEvents`를 부른다. `TurnEvents`(B2-2)는 턴 덧붙이기에만 워크스페이스 줄을
//! 잡고, 줄을 놓은 뒤 `CompactionTrigger::check`를 부른다. `check`(B3-3)는 압축을 새 작업으로 띄우고 기다리지 않는다.
//! 어떤 구현도 자기를 부른 쪽이 쥔 줄을 다시 잡지 않는다.

pub mod fake;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

use tokio::sync::mpsc::UnboundedReceiver;

use crate::core::{Core, HostId};
use crate::error::CoreError;
use crate::harness::Harness;
use crate::registry::BoxFuture;
use crate::types::SessionKind;

// ─── PTY (B3-1 구현, B3-2 사용) ───

/// PTY 하나를 띄울 계획. `pty_host`는 `/bin/zsh -lc "exec <program> <args>"`로 띄운다.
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

/// 하니스 프로세스 종료. 신호로 끝났으면 128 + 신호 번호다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExitInfo {
    pub code: i32,
}

/// PTY 프로세스와 가상 터미널만 다룬다. 붙은 화면·크기 주인은 모른다(그것은 B3-2 `views`).
pub trait PtyHost: Send + Sync {
    fn spawn(&self, plan: SpawnPlan) -> Result<Arc<dyn PtyHandle>, CoreError>;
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
    /// 프로세스가 끝나면 받는 쪽이 닫힌다.
    fn subscribe(&self, from_seq: u64) -> Result<UnboundedReceiver<OutputChunk>, CoreError>;
    /// SIGTERM → 3초 → SIGKILL, 회수까지.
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
}

pub trait TurnEvents: Send + Sync {
    /// 턴 시작 표시(`UserPromptSubmit`·`PreInvocation`).
    fn turn_started(&self, core: Core, target: TurnTarget) -> BoxFuture<'static, Result<(), CoreError>>;
    /// 턴 종료 신호 → transcript 읽기(0·150·500·1500ms) → 턴 기록.
    fn turn_ended(&self, core: Core, target: TurnTarget, signal: TurnSignal) -> BoxFuture<'static, Result<(), CoreError>>;
    /// 세션 끝: 미완 꼬리 기록.
    fn session_ended(&self, core: Core, target: TurnTarget) -> BoxFuture<'static, Result<(), CoreError>>;
}

// ─── 압축 (B3-3 구현, B2-2 사용) ───

pub trait CompactionTrigger: Send + Sync {
    /// 턴을 덧붙인 뒤 부른다. 압축이 필요하면 새 작업으로 띄우고 기다리지 않는다.
    fn check(&self, core: Core, workspace_id: String);
}

// ─── 서브 (B4-1 구현·사용) ───

pub trait SubagentOps: Send + Sync {
    /// 서브 하나 정리(spec/02 4.13절).
    fn cleanup(&self, core: Core, workspace_id: String, session_id: String) -> BoxFuture<'static, Result<(), CoreError>>;
    /// 메인 세션의 서브 id 목록.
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
    fn count(&self) -> u32;
    fn list(&self) -> Vec<RunningSession>;
}

// ─── 사용량 (B2-5 구현, B3-3 사용) ───

pub trait UsageView: Send + Sync {
    /// spec/03 8.3절: 5시간·주간 창 중 사용률 100% 이상이고 회복 시각이 아직 오지 않은 창이 있으면 참.
    /// 회복 시각이 없으면 다음 조회 전까지 참. 스냅샷이 없거나 조회하지 못했으면 거짓.
    fn is_exhausted(&self, harness: Harness, now: SystemTime) -> bool;
}

// ─── 세션 명부 (B2-1 구현, 서버 사용) ───

pub trait SessionDirectory: Send + Sync {
    /// `workspace.json`의 세션 명부에 그 세션이 있는가. CLI·훅 요청의 `not-found` 판정에 쓴다.
    fn exists(&self, core: Core, workspace_id: String, session_id: String) -> BoxFuture<'static, bool>;
}

// ─── 붙은 화면 (B3-2 구현, `Core::emit_to_viewers` 사용) ───

pub trait ViewerLookup: Send + Sync {
    /// 그 세션에 붙은 화면.
    fn viewers(&self, session_id: &str) -> Vec<HostId>;
}

// ─── 하니스 세션 이름 (B3-2 `harness_name` 구현, B2-2 사용) ───

pub trait SessionNames: Send + Sync {
    /// 턴을 기록한 뒤 하니스가 저장한 세션 이름을 다시 읽어 세션 이름에 반영한다.
    fn refresh(&self, core: Core, workspace_id: String, session_id: String) -> BoxFuture<'static, ()>;
}
