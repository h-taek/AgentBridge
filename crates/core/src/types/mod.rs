//! 여러 모듈과 메시지 규약이 함께 쓰는 데이터 모양과 상한 상수(spec/03 3.1·6.3·8절, spec/02 3.4절).
//!
//! 선택 칸은 `skip_serializing_if`로 빼고, `null`이 형식의 일부인 칸(`modelSessionId`·`closedAt` 등)만 `null`을 쓴다.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::harness::Harness;
use crate::registry::Registry;

// ─── 상한 상수 ───

/// IR 항목 상한(spec/03 8.4절).
pub mod ir_cap {
    pub const DECISIONS: usize = 5;
    pub const FILES: usize = 5;
    pub const COMMANDS: usize = 3;
    pub const TESTS: usize = 3;
    pub const PENDING: usize = 3;
}

/// 턴 상한(spec/03 8.1절).
pub mod turn_cap {
    /// 사용자 글(UTF-8 바이트).
    pub const USER_BYTES: usize = 8 * 1024;
    /// 도구 인자(글자).
    pub const TOOL_ARG_CHARS: usize = 500;
}

/// 압축 트리거(spec/03 8.2절).
pub mod compaction_trigger {
    pub const COUNT_THRESHOLD: usize = 6;
    pub const BYTES_THRESHOLD: usize = 192 * 1024;
    pub const KEEP_RECENT: usize = 3;
    pub const MAX_BATCH_BYTES: usize = 64 * 1024;
}

/// `turns.jsonl` 회전 기준(spec/03 8.1절).
pub mod turns_rotate {
    pub const MAX_BYTES: u64 = 5 * 1024 * 1024;
    pub const MAX_RECORDS: usize = 1000;
}

/// 답변 상세도(설정 `turns.assistantDetail`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
pub enum AssistantDetail {
    Full,
    Compact,
    Minimal,
}

impl AssistantDetail {
    /// (전체 상한, 앞 글자 수, 뒤 글자 수).
    pub fn cap(self) -> (usize, usize, usize) {
        match self {
            AssistantDetail::Full => (50_000, 49_000, 1_000),
            AssistantDetail::Compact => (5_000, 4_000, 1_000),
            AssistantDetail::Minimal => (1_000, 800, 200),
        }
    }
}

// ─── 세션 ───

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
pub enum SessionKind {
    Cli,
    Shell,
}

/// 세션 활동(spec/03 7.5절): 표시 없음·진행 중·완료·실패·모름.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
pub enum SessionActivity {
    Idle,
    Running,
    Done,
    /// 턴이 실패로 끝난 뒤 아직 보지 않음.
    Failed,
    Unknown,
}

/// 서브의 역할(spec/02 4.7절). 없으면 보통 서브다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
pub enum AgentRole {
    /// 자기 서브를 띄울 수 있다.
    Orchestrator,
}

/// 세션의 자리(spec/02 4.7절). 부모가 있으면 서브이고, 역할이 적혀 있으면 오케스트레이터다.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Seat {
    #[default]
    Main,
    Orchestrator,
    Sub,
}

impl Seat {
    pub fn of(parent: Option<&str>, role: Option<AgentRole>) -> Self {
        match (parent, role) {
            (None, _) => Seat::Main,
            (Some(_), Some(AgentRole::Orchestrator)) => Seat::Orchestrator,
            (Some(_), None) => Seat::Sub,
        }
    }
}

/// `workspace.json`의 세션 명부 한 줄(spec/03 6.3절).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct SessionMeta {
    pub session_id: String,
    /// 하니스. 셸 세션은 null.
    pub model: Option<Harness>,
    /// null이면 캡처 대기 또는 셸 세션. 옛 기록의 claude 세션은 세션 id와 같다고 본다.
    pub model_session_id: Option<String>,
    /// claude가 `/clear`로 넘어가기 전 하니스 세션 id들(옛 것부터, spec/03 10.3절).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub prior_model_session_ids: Option<Vec<String>>,
    /// hermes 대화가 있는 Hermes 홈. 프로필을 바꿔도 그 대화의 gateway에 붙는다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub hermes_home: Option<String>,
    /// 이 세션에만 주는 실행 인자(`--args`). 다시 열 때 붙인다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub launch_args: Option<Vec<String>>,
    pub created_at: String,
    pub closed_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub pending_harness_title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub kind: Option<SessionKind>,
    /// 셸 세션의 셸 경로.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub shell: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub last_chatted_at: Option<String>,
    /// 띄운 모델(메인 세션도 쓴다).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub sub_model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub sub_effort: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub parent_session_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub agent_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub agent_role: Option<AgentRole>,
    /// 격리해서 띄운 서브면 참.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub isolated: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub last_opened_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub cleaned_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub merged_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub round_kept_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub board_hidden_at: Option<String>,
    /// 고정한 시각(spec/02 2.2절).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub pinned_at: Option<String>,
}

/// 같은 디스크 안 이동·이름 변경을 알아보는 폴더 표지. 셋이 모두 같아야 같은 폴더다.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct FolderMark {
    pub dev: String,
    pub ino: String,
    pub birthtime_ns: String,
}

// ─── IR ───

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
pub enum IrFileStatus {
    Modified,
    Created,
    Deleted,
    Read,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
pub enum IrTestStatus {
    Passed,
    Failed,
    Pending,
    Skipped,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct IrMeta {
    pub created_at: String,
    pub updated_at: String,
    pub last_model: Harness,
    pub workspace_path: String,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct IrIntent {
    pub goal: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub role: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub constraints: Option<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct IrDecision {
    pub topic: String,
    pub choice: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub rationale: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub ts: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct IrFile {
    pub path: String,
    pub status: IrFileStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub last_read_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub summary: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct IrCommand {
    pub cmd: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub exit_code: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub summary: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub full_output_ref: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct IrTest {
    pub name: String,
    pub status: IrTestStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub failure_summary: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct IrPending {
    pub task: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub blockers: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub next_step: Option<String>,
}

/// IR 전체(`ir.json`). git 칸은 없다.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct Ir {
    pub context_id: String,
    pub meta: IrMeta,
    pub intent: IrIntent,
    pub decisions: Vec<IrDecision>,
    pub files: Vec<IrFile>,
    pub commands: Vec<IrCommand>,
    pub tests: Vec<IrTest>,
    pub pending: Vec<IrPending>,
}

// ─── 턴 ───

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct TurnToolCall {
    pub tool: String,
    pub arg: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub summary: Option<String>,
}

/// `turns.jsonl` 한 줄.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct TurnRecord {
    pub id: String,
    pub workspace_id: String,
    pub session_id: String,
    pub model: Harness,
    pub started_at: String,
    pub completed_at: String,
    pub user: String,
    pub user_bytes: u64,
    pub assistant_body: String,
    pub assistant_body_bytes: u64,
    pub tool_calls: Vec<TurnToolCall>,
}

// ─── 장기 기억 ───

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
pub enum MemoryScope {
    Global,
    Project,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
pub enum MemoryType {
    User,
    Feedback,
    Project,
    Reference,
}

/// 기억 입력 상한(spec/02 3.4절). 길이는 UTF-16 단위다.
pub mod memory_cap {
    pub const NAME: usize = 60;
    pub const DESCRIPTION: usize = 150;
    pub const BODY: usize = 20_000;
}

/// 기억 목록의 한 줄.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct MemoryEntry {
    pub name: String,
    pub description: String,
    #[serde(rename = "type")]
    pub memory_type: MemoryType,
    pub pinned: bool,
    /// 기억 파일 절대 경로.
    pub path: String,
}

/// 기억 한 건의 전문.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct MemoryDoc {
    #[serde(flatten)]
    pub entry: MemoryEntry,
    pub scope: MemoryScope,
    pub body: String,
}

// ─── 사용량 ───

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
pub enum UsageStatus {
    Ok,
    Unauthenticated,
    Unavailable,
    Unsupported,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
pub enum UsageWindowId {
    Session,
    Weekly,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub enum UsageGroupId {
    #[serde(rename = "gemini")]
    Gemini,
    #[serde(rename = "3p")]
    ThirdParty,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct UsageWindow {
    pub id: UsageWindowId,
    pub used_percent: f64,
    /// 회복 시각(epoch ms). 모르면 null.
    pub resets_at: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct UsageGroup {
    pub id: UsageGroupId,
    pub windows: Vec<UsageWindow>,
}

/// 하니스 하나의 사용량 스냅샷(spec/03 11절).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct UsageSnapshot {
    pub cli: Harness,
    pub plan_name: Option<String>,
    pub windows: Vec<UsageWindow>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub groups: Option<Vec<UsageGroup>>,
    /// 조회 시각(epoch ms).
    pub fetched_at: u64,
    pub status: UsageStatus,
}

// ─── 모델표 ───

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
pub enum ModelTier {
    Frontier,
    Smart,
    Standard,
    Light,
    Off,
}

/// `model-scores.json`의 모델 항목(spec/03 6.3절).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ModelScore {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub coding: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub reasoning: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub agent: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub price_in: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub price_out: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub note: Option<String>,
    pub checked_at: String,
}

// ─── 훅 상태 ───

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
pub enum HookIssueKind {
    /// 훅 설치 실패.
    Install,
    /// 훅 실행·신호 처리 실패.
    Runtime,
}

/// 하니스별 훅 문제(Context 패널 경고 배지).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct HookIssue {
    pub harness: Harness,
    pub kind: HookIssueKind,
    /// 로그의 국문.
    pub reason: String,
    /// 화면이 보일 문장(하니스와 이유 포함).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub text: Option<crate::protocol::Text>,
}

pub fn register(_r: &mut Registry) {}
