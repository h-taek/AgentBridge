//! 메시지 규약(spec/03 5절)의 타입. TypeScript 타입(`packages/ui/src/protocol/`)의 원본이다.
//!
//! - 이름은 camelCase. 선택 칸은 `skip_serializing_if`로 빼고 TS에서 `?:`가 된다.
//! - 정수는 TS에서 `number`다(`export_ts`가 큰 정수 타입을 `number`로 내보낸다).
//! - 요청마다 `Method`를 구현한 표지 타입이 있다(`methods` 모듈). 처리기 등록은 이 표지로 타입을 맞춘다.

pub mod codec;
pub mod methods;

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::error::{CoreError, ErrorKind};
use crate::harness::Harness;
use crate::registry::Registry;
use crate::settings::{SettingsError, SettingsPatch, SettingsValues};
use crate::types::{
    HookIssue, Ir, MemoryDoc, MemoryEntry, MemoryScope, ModelScore, ModelTier, SessionActivity,
    SessionKind, SessionMeta, TurnRecord, UsageSnapshot,
};

/// `hello.protocol`. CLI·훅과 core 사이 메시지 모양이 바뀌면 올린다.
pub const PROTOCOL: u32 = 1;

/// 한 줄 상한(spec/03 5.1절).
pub const MAX_LINE_BYTES: usize = 16 * 1024 * 1024;

/// 요청 표지. `methods` 모듈이 요청마다 하나씩 둔다.
pub trait Method: 'static {
    const NAME: &'static str;
    type Params: serde::de::DeserializeOwned + Serialize + Send + 'static;
    type Result: Serialize + serde::de::DeserializeOwned + Send + 'static;
}

/// 인자·결과가 없는 요청.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
pub struct Empty {}

// ─── 틀 ───

/// 화면이 자기 표시 언어로 만들 문구(spec/03 5.1절). `code`의 문장은 `packages/ui/src/messages`에 있다.
/// 값이 `@<code>`면 화면이 그 문구로 채운다.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct Text {
    pub code: String,
    pub args: BTreeMap<String, String>,
}

impl Text {
    pub fn new<const N: usize>(code: &str, args: [(&str, String); N]) -> Self {
        Text {
            code: code.to_owned(),
            args: args.into_iter().map(|(k, v)| (k.to_owned(), v)).collect(),
        }
    }
}

/// JSON-RPC 오류 객체의 `data`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ErrorData {
    pub kind: ErrorKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub core_version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub running_sessions: Option<u32>,
    /// `closing`의 이유(`hello`가 내려가는 core를 만났을 때). 화면은 `replace`일 때만 새 core를 기다린다(spec/03 2.2절).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub reason: Option<CloseReason>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub text: Option<Text>,
}

/// JSON-RPC 오류 객체. 표준 오류(-32700·-32600·-32601)는 `data`가 없다.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct RpcError {
    pub code: i32,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub data: Option<ErrorData>,
}

impl From<&CoreError> for RpcError {
    fn from(e: &CoreError) -> Self {
        RpcError {
            code: e.kind.rpc_code(),
            message: e.message.clone(),
            data: Some(ErrorData {
                kind: e.kind,
                core_version: e.core_version.clone(),
                running_sessions: e.running_sessions,
                reason: e.close_reason,
                text: e.text.clone(),
            }),
        }
    }
}

impl RpcError {
    pub fn parse_error(message: impl Into<String>) -> Self {
        RpcError {
            code: -32700,
            message: message.into(),
            data: None,
        }
    }
    pub fn invalid_request(message: impl Into<String>) -> Self {
        RpcError {
            code: -32600,
            message: message.into(),
            data: None,
        }
    }
    pub fn method_not_found(method: &str) -> Self {
        RpcError {
            code: -32601,
            message: format!("모르는 요청이다: {method}"),
            data: None,
        }
    }
    /// 도메인 오류로 되돌린다. 표준 오류는 `failed`로 본다.
    pub fn to_core_error(&self) -> CoreError {
        match &self.data {
            Some(d) => CoreError {
                kind: d.kind,
                message: self.message.clone(),
                core_version: d.core_version.clone(),
                running_sessions: d.running_sessions,
                close_reason: d.reason,
                text: d.text.clone(),
            },
            None => CoreError::failed(self.message.clone()),
        }
    }
}

// ─── 연결 시작 ───

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
pub enum ClientKind {
    Host,
    Cli,
    Hook,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
pub enum App {
    Vscode,
    Antigravity,
    Cursor,
    Desktop,
}

/// CLI·훅이 싣는 세션 신원(환경 변수 `ERGANE_WS_DIR`·`ERGANE_WS_SESSION`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct HelloSession {
    pub workspace_dir: String,
    /// `ERGANE_WS_SESSION`이 비었으면 없다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub session_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct HelloParams {
    pub client: ClientKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub app: Option<App>,
    pub version: String,
    pub protocol: u32,
    /// 화면의 제품 버전(익스텐션 · 데스크톱 버전, spec/03 5.2절). `host` 연결만 싣는다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub app_version: Option<String>,
    /// 다른 기기에서 SSH로 붙은 화면(spec/03 5.2 · 7.4절). `host` 연결만 싣는다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub remote: Option<bool>,
    /// 그 앱의 고정 id. 같은 id로 다시 붙으면 옛 연결을 닫는다. `remote`인 연결만 싣는다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub client_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub session: Option<HelloSession>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct HelloResult {
    pub core_version: String,
    pub protocol: u32,
    /// `host` 연결에만 있다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub host_id: Option<String>,
    /// '폴더 없음' 워크스페이스의 폴더(spec/02 2.9절). `host` 연결에만 있다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub scratchpad_path: Option<String>,
    pub running_sessions: u32,
    /// core가 도는 기기(spec/03 5.2절). `host` 연결에만 있다. 이 칸이 없는 옛 core는 macOS다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub platform: Option<Platform>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct Platform {
    #[ts(type = "\"macos\" | \"windows\"")]
    pub os: String,
    /// Windows 빌드 번호.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub build: Option<u32>,
}

impl Platform {
    /// 이 core가 도는 기기.
    pub fn here() -> Platform {
        use ergane_platform::os;
        Platform {
            os: os::NAME.to_owned(),
            build: os::build(),
        }
    }
}

/// 셸 세션에서 고를 수 있는 셸(spec/03 5.3 · 15.4절).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct TerminalShellsResult {
    pub shells: Vec<TerminalShell>,
    /// 고르지 않았을 때의 셸. 목록에 없을 수 있다.
    pub default: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct TerminalShell {
    pub path: String,
    pub name: String,
}

// ─── 화면 ───

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct HostWorkspacesSetParams {
    /// 이 화면이 연 폴더 경로.
    pub workspaces: Vec<String>,
    /// 이 화면이 이미 프로젝트로 알고 있는 워크스페이스 id(기억해 둔 목록을 다시 보낼 때). 그 가운데 저장소에 없는 것은
    /// 지운 것이라 다시 만들지 않고 `deleted`로 답한다.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[ts(optional, as = "Option<Vec<String>>")]
    pub known: Vec<String>,
}

/// `workspace.release`: 다른 화면이 이 워크스페이스를 지우려 한다(spec/02 6.1절).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceReleaseParams {
    pub request_id: String,
    pub workspace_id: String,
    pub phase: ReleasePhase,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
pub enum ReleasePhase {
    /// 저장하지 않은 수정을 저장한다. 아직 아무것도 닫지 않는다.
    Save,
    /// 그 워크스페이스의 탭을 닫고 목록에서 뺀다.
    Close,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceReleasedParams {
    pub request_id: String,
    /// 저장하지 못한 수정의 이름. 비었으면 시킨 일을 마쳤다.
    pub unsaved: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct KindMessage {
    pub kind: ErrorKind,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct HostWorkspace {
    pub path: String,
    /// 막힌 폴더면 null.
    pub workspace_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub error: Option<KindMessage>,
    /// `known`에 담아 알린 프로젝트를 그사이 지웠다. 화면은 그것을 목록에서 뺀다.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[ts(optional, as = "Option<bool>")]
    pub deleted: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct HostWorkspacesSetResult {
    pub workspaces: Vec<HostWorkspace>,
}

// ─── 세션 ───

/// 화면 붙이기용 가상 터미널 내용(spec/03 7.3절).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    pub seq: u64,
    pub data_base64: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct SessionCreateParams {
    pub workspace_path: String,
    pub kind: SessionKind,
    /// `kind: 'cli'`면 있어야 한다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub harness: Option<Harness>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub effort: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub prompt: Option<String>,
    /// 첫 지시와 함께 내용까지 보낼 파일의 절대 경로. opencode는 서버 API의 첨부로 보내고(spec/03 7.7절), codex는 `--image`로
    /// 넘기므로 그림만 받는다(spec/02 6.2절). 다른 하니스는 쓰지 않는다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub files: Option<Vec<String>>,
    /// 셸 세션의 셸. 없으면 `$SHELL`, 그것도 없으면 `/bin/zsh`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub shell: Option<String>,
    pub cols: u16,
    pub rows: u16,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct SessionCreateResult {
    pub session_id: String,
    pub snapshot: Snapshot,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct SessionOpenParams {
    pub session_id: String,
    pub cols: u16,
    pub rows: u16,
    /// 거짓이면 끝난 세션을 이어 띄우지 않고 `running: false`로 답한다(붙지 않는다, spec/03 14.1절). 없으면 참이다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub resume: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct SessionOpenResult {
    pub snapshot: Snapshot,
    pub cols: u16,
    pub rows: u16,
    pub running: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct SessionRef {
    pub session_id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct SessionDetachResult {
    pub ended: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct SessionInputParams {
    pub session_id: String,
    pub data_base64: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct SessionSizeParams {
    pub session_id: String,
    pub cols: u16,
    pub rows: u16,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct SessionSendPromptParams {
    pub session_id: String,
    pub text: String,
}

/// `session.delete`의 답: 7단계에서 정리한 서브마다 영수증 하나(서브가 없으면 빈 목록). 정리에 실패하면 삭제 전체가
/// 오류이므로 여기에는 성공한 정리만 있다.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct SessionDeleteResult {
    pub receipts: Vec<SubReceipt>,
}

/// 서브 정리 영수증(spec/02 4.13절). `text`는 `agent close`가 내는 영수증 문장 그대로다.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct SubReceipt {
    pub name: String,
    /// 지운 worktree나 브랜치가 있었는가.
    pub isolated: bool,
    pub ok: bool,
    pub text: String,
    /// 지운 브랜치.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub branch: Option<String>,
    /// 지운 브랜치의 끝 커밋. 화면이 되살리는 명령을 만든다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub sha: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct SessionClosePlanResult {
    /// 턴이 진행 중이다.
    pub working: bool,
    /// 이 화면 말고 붙은 화면 수.
    pub other_viewers: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct SessionRenameParams {
    pub session_id: String,
    pub title: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct SessionSetPinnedParams {
    pub session_id: String,
    pub pinned: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceRef {
    pub workspace_id: String,
}

/// `session.list`의 한 줄: `SessionMeta`에 도는 상태를 더한 것.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct SessionListItem {
    #[serde(flatten)]
    pub meta: SessionMeta,
    pub running: bool,
    pub activity: SessionActivity,
    /// 세션의 작업 폴더(격리 서브는 worktree).
    pub cwd: String,
    /// 붙은 화면 수.
    pub viewers: u32,
}

// ─── 첨부 ───

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct AttachmentSaveParams {
    pub workspace_id: String,
    /// 첨부를 붙인 세션(그 워크스페이스의 세션).
    pub session_id: String,
    pub name: String,
    pub data_base64: String,
    /// 조각으로 나눠 보내는 파일(spec/03 5.4절 첨부). 없으면 한 번에 저장한다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub upload: Option<AttachmentUpload>,
}

/// 디스크의 파일 하나를 그 세션의 첨부로 복사한다(데스크톱 앱의 Finder 끌어 놓기 · 새 세션 '+', spec/03 5.3절 첨부).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct AttachmentImportParams {
    pub workspace_id: String,
    pub session_id: String,
    /// 복사할 파일의 절대 경로.
    pub path: String,
}

/// 모든 워크스페이스 세션들의 첨부 전부, 붙인 시각이 최근인 순(라이브러리 화면, spec/02 6.5절).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct AttachmentListResult {
    pub files: Vec<AttachmentFile>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct AttachmentFile {
    pub path: String,
    pub size: u64,
    /// 붙인 시각(파일 수정 시각, ISO 8601).
    pub added_at: String,
    pub session_id: String,
    pub workspace_id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct AttachmentDeleteParams {
    pub path: String,
}

/// 조각 전송: 같은 `id`의 조각을 받은 차례로 이어 붙이고 `last`에서 제자리로 옮긴다.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct AttachmentUpload {
    /// 화면이 정한 임의 id(파일 이름 한 조각에 쓸 수 있는 글자).
    pub id: String,
    pub last: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct PathResult {
    pub path: String,
}

// ─── 보드 ───

/// 보드 카드 하나(spec/02 2.7절). 숨긴 카드도 판에 남고 `hidden`이 참이다(숨김은 카드 선정 뒤 적용).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct BoardCard {
    pub session_id: String,
    pub harness: Harness,
    /// 세션 이름.
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub parent_session_id: Option<String>,
    /// 하니스 프로세스가 돈다(열린 카드).
    pub running: bool,
    pub activity: SessionActivity,
    /// 마지막 활동 시각(마지막 대화, 없으면 생성 시각).
    pub last_activity_at: String,
    pub hidden: bool,
}

/// 워크스페이스 묶음 하나. 판의 묶음 순서가 곧 화면 순서와 색 순서다.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct BoardGroup {
    pub workspace_id: String,
    pub title: String,
    pub workspace_path: String,
    /// 붙은 화면이 연 워크스페이스다.
    pub open: bool,
    /// 읽는 순서(부모 바로 뒤에 서브).
    pub cards: Vec<BoardCard>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct Board {
    pub groups: Vec<BoardGroup>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct BoardOpenResult {
    /// `session.reveal`을 보낸 화면.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub revealed_in: Option<String>,
    /// 연 창이 없으면 새 창으로 열 폴더 경로.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub needs_window: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct BoardSetHiddenParams {
    pub session_ids: Vec<String>,
    pub hidden: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceRenameParams {
    pub workspace_id: String,
    pub title: String,
}

/// `workspace.list`: Ergane 저장소(`workspaces/`)에 있는 워크스페이스 전부(화면이 열었든 안 열었든). 최근에 바뀐 것부터.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceListResult {
    pub workspaces: Vec<WorkspaceInfo>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceInfo {
    pub workspace_id: String,
    pub title: String,
    /// 사용자의 프로젝트 폴더(정규화된 절대 경로). 지금은 없을 수도 있다.
    pub workspace_path: String,
}

// ─── 맥락 ───

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
pub enum IrSource {
    Current,
    Snapshot,
    None,
}

/// 보관된 이전 스냅샷 하나(`archive/compressed_<TS>.jsonl`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct IrSnapshotEntry {
    /// 파일 이름.
    pub name: String,
    pub archived_at: String,
    pub ir: Ir,
    /// 흡수된 원본 턴 수.
    pub turn_count: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ContextGetResult {
    /// `irSource`가 `none`이면 없다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub ir: Option<Ir>,
    pub ir_source: IrSource,
    /// 아직 요약에 흡수되지 않은 원문 턴.
    pub turns: Vec<TurnRecord>,
    /// 최신이 앞이다.
    pub snapshots: Vec<IrSnapshotEntry>,
    pub hooks: Vec<HookIssue>,
}

/// 정제 실행 결과(spec/03 8.3절). `off`·`no-candidate`·`busy`는 실행하지 않은 경우다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "kebab-case")]
pub enum RefineOutcome {
    Success,
    Quota,
    Empty,
    InvalidIr,
    Unavailable,
    SpawnError,
    Off,
    NoCandidate,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ContextRefineResult {
    pub outcome: RefineOutcome,
    /// 마지막으로 실행한 하니스.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub harness: Option<Harness>,
}

// ─── 기억 ───

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct MemoryListResult {
    pub global: Vec<MemoryEntry>,
    pub project: Vec<MemoryEntry>,
    /// 프로젝트 기억 키(spec/02 3.4절).
    pub project_key: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct MemoryReadParams {
    pub scope: MemoryScope,
    pub name: String,
    /// `project` 기억을 읽을 때 어느 워크스페이스의 프로젝트인지.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub workspace_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct MemorySetPinnedParams {
    pub scope: MemoryScope,
    pub name: String,
    pub pinned: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub workspace_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct MemoryDeleteParams {
    pub scope: MemoryScope,
    pub name: String,
    /// `project` 기억을 지울 때 어느 워크스페이스의 프로젝트인지.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub workspace_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct MemoryPathsResult {
    /// 전역 기억 폴더(`docs/`).
    pub global: String,
    /// 이 워크스페이스의 프로젝트 기억 폴더(`docs/`). 아직 없을 수 있다.
    pub project: String,
}

// ─── 사용량·모델 ───

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct UsageResult {
    /// 자격증명이 있는 하니스만, claude·codex·agy 순.
    pub snapshots: Vec<UsageSnapshot>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ModelsTableParams {
    /// 비면 셋 다.
    pub harnesses: Vec<Harness>,
}

/// 모델 행 하나(spec/02 4.14절).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ModelRow {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub tier: Option<ModelTier>,
    /// 낮은 순. 없으면 비었다.
    pub efforts: Vec<String>,
    /// 모델표 기록. 없으면 '표에 없음'.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub score: Option<ModelScore>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct HarnessModels {
    pub harness: Harness,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub usage: Option<UsageSnapshot>,
    pub models: Vec<ModelRow>,
    /// 조회 실패 사유. 있으면 `models`는 비었다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ModelsTableResult {
    pub harnesses: Vec<HarnessModels>,
    /// 모델표 파일을 읽지 못한 사유.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub scores_error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ModelsSetParams {
    pub id: String,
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
    /// 빈 문자열은 비고를 지운다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub note: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub tier: Option<ModelTier>,
    /// 등급을 적을 하니스. 비우면 모든 하니스에 같은 등급을 적는다. `tier` 없이는 거절한다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub harness: Option<Harness>,
}

// ─── 설정 ───

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct SettingsGetResult {
    pub values: SettingsValues,
    pub errors: Vec<SettingsError>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct SettingsSetParams {
    pub patch: SettingsPatch,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct SettingsMigrateParams {
    pub values: SettingsPatch,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct SettingsMigrateResult {
    /// 파일을 새로 만들었다(파일이 이미 있으면 거짓).
    pub written: bool,
}

/// 설정 JSON Schema(`ergane settings-schema`와 같은 값).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(transparent)]
pub struct JsonSchema(#[ts(type = "Record<string, unknown>")] pub serde_json::Value);

// ─── 설치 ───

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct InstallItem {
    pub harness: Harness,
    pub path: String,
    pub installed: bool,
    /// 스킬의 Ergane 버전 표지.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub version: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct InstallStatusResult {
    /// 설치본 실행 파일 경로.
    pub cli_path: String,
    /// 설치본 실행 파일 버전. 없거나 읽지 못하면 없다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub cli_version: Option<String>,
    pub hooks: Vec<InstallItem>,
    pub skills: Vec<InstallItem>,
    /// claude `permissions.allow` 규칙, codex 규칙 파일.
    pub allow_rules: Vec<InstallItem>,
    pub issues: Vec<HookIssue>,
}

/// 하니스 하나의 설치·로그인 상태(설정의 에이전트 페이지).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct HarnessInstallInfo {
    pub harness: Harness,
    /// 로그인 셸에서 찾은 실행 파일 절대 경로. 못 찾으면 없다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub path: Option<String>,
    /// 그 실행 파일 `--version` 출력의 첫 줄. 실행하지 못했거나 시한을 넘기면 없다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub version: Option<String>,
    /// 사용량 조회가 읽는 인증 정보가 있는가.
    pub logged_in: bool,
}

/// `claude`·`codex`·`agy` 순서로 셋 다 담는다.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct InstallHarnessesResult {
    pub harnesses: Vec<HarnessInstallInfo>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct InstallRepairParams {
    pub harness: Harness,
}

// ─── 뷰어 ───

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ViewerOpenParams {
    /// 서버가 내보낼 루트 폴더.
    pub root: String,
    /// 처음 보일 HTML 파일.
    pub file: String,
    /// 뷰어를 iframe에 띄우는 화면의 출처. 짚기 스크립트가 이 출처로 메시지를 보낸다. 없으면 뷰어 서버 자신의 출처.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub webview_origin: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ViewerOpenResult {
    pub viewer_id: String,
    pub url: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ViewerRef {
    pub viewer_id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ViewerResolveParams {
    pub viewer_id: String,
    pub url: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ViewerResolveResult {
    pub file: String,
}

// ─── 검색 ───

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct SearchQueryParams {
    pub text: String,
    pub workspace_ids: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct SearchSessionHit {
    pub workspace_id: String,
    pub session_id: String,
    /// 세션 이름.
    pub title: String,
    /// 워크스페이스 제목.
    pub workspace_title: String,
    /// 세션의 마지막 활동 시각(ISO 8601). 마지막 대화, 없으면 생성 시각.
    pub updated_at: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
pub enum ConversationSource {
    /// 원문 턴(`turns.jsonl`).
    Turn,
    /// 요약(`ir.json`).
    Ir,
    /// 스냅샷(`archive/`).
    Snapshot,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct SearchConversationHit {
    pub source: ConversationSource,
    pub workspace_id: String,
    /// 원문 턴의 세션.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub session_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub turn_id: Option<String>,
    /// 스냅샷 파일 이름.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub snapshot_name: Option<String>,
    /// 결과 줄 제목(세션 이름, 요약·스냅샷이면 워크스페이스 제목).
    pub title: String,
    /// 찾은 대목.
    pub excerpt: String,
    /// 그 기록을 남긴 시각(ISO 8601). 원문 턴은 턴이 끝난 시각, 요약은 요약을 마지막으로 고친 시각, 스냅샷은 보관한 시각.
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct SearchQueryResult {
    pub sessions: Vec<SearchSessionHit>,
    pub conversations: Vec<SearchConversationHit>,
}

// ─── 모니터 ───

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct LabelValue {
    pub label: String,
    pub value: f64,
    /// `#rgb`·`#rrggbb`. 없으면 기본 색.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub color: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct MonitorSeries {
    pub label: String,
    /// `[x, y]` 쌍.
    pub points: Vec<(f64, f64)>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub color: Option<String>,
}

/// 모니터 항목의 종류별 칸(spec/02 6.9절).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum MonitorBody {
    Progress {
        value: f64,
        max: f64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        label: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        color: Option<String>,
    },
    Text {
        text: String,
    },
    Donut {
        slices: Vec<LabelValue>,
    },
    Line {
        series: Vec<MonitorSeries>,
        #[serde(default, rename = "xLabel", skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        x_label: Option<String>,
        #[serde(default, rename = "yLabel", skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        y_label: Option<String>,
    },
    Bar {
        bars: Vec<LabelValue>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        unit: Option<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct MonitorItem {
    pub key: String,
    pub title: String,
    #[serde(flatten)]
    pub body: MonitorBody,
    pub updated_at: String,
    /// 갱신 명령(`monitor watch`). 없으면 `monitor set`으로만 바뀐다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub watch: Option<MonitorWatch>,
    /// 마지막 갱신이 실패한 문구. 다음 갱신이 성공하면 빠진다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub error: Option<String>,
}

/// 모니터 항목의 갱신 명령과 주기(spec/02 6.9절).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct MonitorWatch {
    /// `/bin/sh -c`로 돌릴 명령. 항목 JSON을 표준 출력으로 낸다.
    pub cmd: String,
    /// 한 번 끝난 뒤 다음 실행까지 기다리는 초.
    pub every: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct MonitorListResult {
    /// 넣은 순서.
    pub items: Vec<MonitorItem>,
}

// ─── 코드 그래프 ───

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
pub enum GraphState {
    /// 첫 색인이 끝나지 않았다.
    Indexing,
    Ready,
    /// 설정에서 껐다.
    Off,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct GraphChanged {
    pub workspace_id: String,
    pub state: GraphState,
    /// 읽은 파일 수와 전체 파일 수.
    pub done: usize,
    pub total: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct GraphOverviewResult {
    pub state: GraphState,
    pub done: usize,
    pub total: usize,
    pub files: Vec<GraphFileNode>,
    /// 이어진 두 파일. 값은 `files`의 순번이다.
    pub links: Vec<(u32, u32)>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct GraphFileNode {
    pub path: String,
    /// 담긴 심볼 수.
    pub symbols: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct GraphFileParams {
    pub workspace_id: String,
    pub path: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct GraphFileResult {
    pub functions: Vec<GraphFunction>,
    pub calls: Vec<GraphCall>,
    pub links: Vec<GraphLink>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct GraphFunction {
    pub name: String,
    pub line: u32,
}

/// 같은 파일 안의 호출. `from`과 `to`는 `functions`의 순번이다.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct GraphCall {
    pub from: u32,
    pub to: u32,
    pub certain: bool,
}

/// 다른 파일과의 관계.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct GraphLink {
    pub path: String,
    /// 이 파일의 함수(`functions`의 순번). 함수 밖의 관계(import 등)면 없다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub function: Option<u32>,
    /// 저쪽의 심볼 이름. 심볼이 아니라 파일과의 관계면 없다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub name: Option<String>,
    pub direction: GraphDirection,
    pub certain: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
pub enum GraphDirection {
    /// 저쪽이 이 파일을 쓴다.
    In,
    /// 이 파일이 저쪽을 쓴다.
    Out,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct GraphSearchParams {
    pub workspace_id: String,
    pub text: String,
}

/// 이름이 맞는 파일이나 심볼. 파일이면 `function`과 `line`이 없다.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct GraphHit {
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub function: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub line: Option<u32>,
}

// ─── 알림 ───

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "kebab-case")]
pub enum NoticeKind {
    RefineFallback,
    RefineFailed,
    RefineNoCandidate,
    LaunchArgsDropped,
    /// 띄우려는 하니스의 실행 파일을 로그인 셸에서 찾지 못했다.
    CliNotFound,
    /// 미뤄 둔 하니스 이름 넣기가 실패해 하니스 이름으로 되돌렸다.
    RenameFailed,
    CodexHooksTrust,
    HookFailed,
    OrphanTreesCleaned,
    SettingsInvalid,
    /// 기동 복구가 실패해 저장소를 바꾸는 요청을 거절하는 중이다(standing notice).
    RecoveryFailed,
}

/// 알림 단추 id. 단추 이름(`label`)은 core가 정한다.
pub mod notice_action_id {
    /// 다시 보지 않기(`codex-hooks-trust`). 화면이 종류별로 기억한다.
    pub const MUTE: &str = "mute";
    /// 다시 설치(`hook-failed`) → `install.repair`.
    pub const REINSTALL: &str = "reinstall";
    /// 파일 열기(`settings-invalid`). 화면이 설정 파일을 편집기로 연다.
    pub const OPEN_FILE: &str = "open-file";
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct NoticeButton {
    pub id: String,
    pub label: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct NoticeEvent {
    pub notice_id: String,
    pub kind: NoticeKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub harness: Option<Harness>,
    /// 로그와, 이 `text`를 모르는 화면이 쓰는 국문.
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub text: Option<Text>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub actions: Option<Vec<NoticeButton>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct NoticeActionParams {
    pub notice_id: String,
    pub action_id: String,
}

// ─── 업데이트 안내 ───

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct WhatsNewTakeParams {
    /// 화면의 표시 언어(`ko`, `en`, `en-us` …). 앞 두 글자로 문서를 고른다.
    pub locale: String,
}

/// 보일 안내가 없으면 두 칸 모두 없다(`{}`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct WhatsNewTakeResult {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub version: Option<String>,
    /// 푼 마크다운 문서의 절대 경로.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub path: Option<String>,
}

// ─── core ───

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct CoreReplaceParams {
    pub expected_sessions: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
pub enum CloseReason {
    Replace,
    Idle,
}

/// `core.json`(spec/03 6.3절).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct CoreInfo {
    pub pid: u32,
    pub version: String,
    pub protocol: u32,
    pub started_at: String,
    /// 붙을 pipe 이름(spec/03 15.3절). macOS는 소켓 경로가 정해져 있어 없다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub endpoint: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct BrowserCommandParams {
    pub request_id: String,
    pub session_id: String,
    pub workspace_id: String,
    pub argv: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct BrowserResultParams {
    pub request_id: String,
    pub exit_code: i32,
    pub stdout: String,
    pub stderr: String,
}

// ─── CLI·훅 ───

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct CliRunParams {
    pub argv: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct CliRunResult {
    pub stdout: String,
    pub stderr: String,
    pub exit_code: i32,
}

impl CliRunResult {
    pub fn ok(stdout: impl Into<String>) -> Self {
        CliRunResult {
            stdout: stdout.into(),
            stderr: String::new(),
            exit_code: 0,
        }
    }
    pub fn err(stderr: impl Into<String>, exit_code: i32) -> Self {
        CliRunResult {
            stdout: String::new(),
            stderr: stderr.into(),
            exit_code,
        }
    }
}

/// 훅 헬퍼가 함께 보내는 환경 변수.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, TS)]
pub struct HookEnv {
    #[serde(
        rename = "CODEX_THREAD_ID",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    #[ts(optional)]
    pub codex_thread_id: Option<String>,
    #[serde(
        rename = "ANTIGRAVITY_CONVERSATION_ID",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    #[ts(optional)]
    pub antigravity_conversation_id: Option<String>,
    /// claude의 진입 방식. 화면은 `cli`, `claude -p`는 `sdk-cli`다.
    #[serde(
        rename = "CLAUDE_CODE_ENTRYPOINT",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    #[ts(optional)]
    pub claude_code_entrypoint: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct HookEventParams {
    pub agent: Harness,
    pub event: String,
    /// 훅 입력 그대로.
    pub stdin: String,
    pub env: HookEnv,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct HookSpecificOutput {
    pub hook_event_name: String,
    pub additional_context: String,
}

/// 하니스에 낼 훅 응답(spec/05 3.2절). 네 모양 모두 이 칸들의 조합이다.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct HookOutput {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub hook_specific_output: Option<HookSpecificOutput>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub suppress_output: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub decision: Option<String>,
}

impl HookOutput {
    /// 맥락을 넣지 않는 기본 응답. core가 실패해도 헬퍼는 이것을 낸다.
    pub fn empty_for(agent: Harness, event: &str) -> HookOutput {
        // `Interrupt`는 빈 객체다. codex는 이 이벤트의 출력에서 모르는 칸을 거절한다(spec/03 10.3절).
        if event == "Interrupt" {
            return HookOutput::default();
        }
        let stop = event == "Stop" || event == "StopFailure";
        match (agent, stop) {
            (Harness::Agy, true) => HookOutput {
                decision: Some("stop".into()),
                ..Default::default()
            },
            (Harness::Agy, false) | (Harness::Opencode | Harness::Hermes, _) => {
                HookOutput::default()
            }
            (_, true) => HookOutput {
                suppress_output: Some(true),
                ..Default::default()
            },
            (_, false) => HookOutput {
                hook_specific_output: Some(HookSpecificOutput {
                    hook_event_name: event.to_owned(),
                    additional_context: String::new(),
                }),
                suppress_output: Some(true),
                decision: None,
            },
        }
    }
}

// ─── 이벤트 ───

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct SessionOutputParams {
    pub session_id: String,
    pub seq: u64,
    pub data_base64: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct SessionExitParams {
    pub session_id: String,
    /// 종료 코드. 신호로 끝났으면 128 + 신호 번호.
    pub code: i32,
    /// 프로세스가 스스로 끝났다. 우리가 끝낸 것(탭 닫기 · `agent stop` · `session.end` 등)이면 없다.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[ts(optional, as = "Option<bool>")]
    pub spontaneous: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct CoreClosingParams {
    pub reason: CloseReason,
}

/// core → 화면 이벤트(spec/03 5.5절). 줄 위에서는 `{ jsonrpc: "2.0", method, params }`다.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(tag = "method", content = "params")]
pub enum Event {
    #[serde(rename = "session.output")]
    SessionOutput(SessionOutputParams),
    #[serde(rename = "session.size")]
    SessionSize(SessionSizeParams),
    #[serde(rename = "session.resync")]
    SessionResync(SessionRef),
    #[serde(rename = "session.exit")]
    SessionExit(SessionExitParams),
    #[serde(rename = "session.removed")]
    SessionRemoved(SessionRef),
    /// core가 그 세션을 끝내려 한다. 화면은 그 탭을 확인 없이 닫는다(끝난 PTY 화면이 남지 않게 끝내기 전에 보낸다).
    #[serde(rename = "session.closeTab")]
    SessionCloseTab(SessionRef),
    #[serde(rename = "sessions.changed")]
    SessionsChanged(WorkspaceRef),
    #[serde(rename = "session.reveal")]
    SessionReveal(SessionRef),
    #[serde(rename = "session.openTab")]
    SessionOpenTab(SessionRef),
    #[serde(rename = "board.changed")]
    BoardChanged,
    #[serde(rename = "context.changed")]
    ContextChanged(WorkspaceRef),
    #[serde(rename = "memory.changed")]
    MemoryChanged,
    #[serde(rename = "usage.changed")]
    UsageChanged,
    #[serde(rename = "hooks.changed")]
    HooksChanged,
    #[serde(rename = "settings.changed")]
    SettingsChanged,
    #[serde(rename = "viewer.fileChanged")]
    ViewerFileChanged(ViewerRef),
    #[serde(rename = "browser.command")]
    BrowserCommand(BrowserCommandParams),
    #[serde(rename = "workspace.release")]
    WorkspaceRelease(WorkspaceReleaseParams),
    #[serde(rename = "monitor.changed")]
    MonitorChanged(WorkspaceRef),
    #[serde(rename = "graph.changed")]
    GraphChanged(GraphChanged),
    #[serde(rename = "attachments.changed")]
    AttachmentsChanged,
    #[serde(rename = "notice")]
    Notice(NoticeEvent),
    #[serde(rename = "core.closing")]
    CoreClosing(CoreClosingParams),
}

impl Event {
    /// 보낼 줄 한 줄(개행 포함).
    pub fn to_line(&self) -> Vec<u8> {
        let mut v = serde_json::to_value(self).expect("event serializes");
        if let Some(obj) = v.as_object_mut() {
            obj.insert("jsonrpc".into(), "2.0".into());
        }
        let mut line = serde_json::to_vec(&v).expect("event serializes");
        line.push(b'\n');
        line
    }
}

// ─── TS 내보내기 ───

fn ts_config() -> ts_rs::Config {
    ts_rs::Config::new().with_large_int("number")
}

/// 모든 메시지 타입을 `dir`에 TS 파일로 내보낸다(타입마다 파일 하나, `methods.ts`, `index.ts`).
/// ts-rs는 필드에 doc 주석이 있으면 `{ `·`field: T, ` 뒤에 공백을 남긴다. 생성물의 줄 끝 공백을 지운다.
fn trim_generated_lines(dir: &Path) -> Result<(), String> {
    for entry in std::fs::read_dir(dir).map_err(|e| e.to_string())? {
        let path = entry.map_err(|e| e.to_string())?.path();
        if path.extension().is_none_or(|e| e != "ts") {
            continue;
        }
        let text = std::fs::read_to_string(&path).map_err(|e| e.to_string())?;
        if !text.lines().any(|l| l.ends_with([' ', '\t'])) {
            continue;
        }
        let mut out: String = text
            .lines()
            .map(str::trim_end)
            .collect::<Vec<_>>()
            .join("\n");
        if text.ends_with('\n') {
            out.push('\n');
        }
        std::fs::write(&path, out).map_err(|e| e.to_string())?;
    }
    Ok(())
}

pub fn export_ts(dir: &Path) -> Result<(), String> {
    let cfg = ts_config().with_out_dir(dir);
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    methods::export_types(&cfg).map_err(|e| e.to_string())?;
    trim_generated_lines(dir)?;
    let mut names: BTreeSet<String> = BTreeSet::new();
    for entry in std::fs::read_dir(dir).map_err(|e| e.to_string())? {
        let name = entry
            .map_err(|e| e.to_string())?
            .file_name()
            .to_string_lossy()
            .into_owned();
        if let Some(stem) = name.strip_suffix(".ts")
            && stem != "index"
            && stem != "methods"
        {
            names.insert(stem.to_owned());
        }
    }
    std::fs::write(dir.join("methods.ts"), methods::methods_ts(&cfg, &names))
        .map_err(|e| e.to_string())?;
    let mut index =
        String::from("// 생성 파일이다. crates/core의 protocol 시험이 만든다. 고치지 않는다.\n");
    for n in &names {
        index.push_str(&format!("export type {{ {n} }} from \"./{n}\";\n"));
    }
    index.push_str("export type { MethodName, RequestMap, RequestParams, RequestResult } from \"./methods\";\n");
    index.push_str("export { METHOD_NAMES, PROTOCOL } from \"./methods\";\n");
    std::fs::write(dir.join("index.ts"), index).map_err(|e| e.to_string())?;
    Ok(())
}

pub fn register(_r: &mut Registry) {}

#[cfg(test)]
mod tests {
    use super::*;

    // 잡는 결함: core가 없을 때 헬퍼가 하니스마다 다른 빈 응답 모양을 틀리게 내 하니스가 훅 출력을 거절한다.
    // 기대값 출처: spec/05 3.2절 표.
    #[test]
    fn empty_hook_output_follows_spec_table() {
        let s = |a, e| serde_json::to_string(&HookOutput::empty_for(a, e)).unwrap();
        assert_eq!(
            s(Harness::Codex, "UserPromptSubmit"),
            r#"{"hookSpecificOutput":{"hookEventName":"UserPromptSubmit","additionalContext":""},"suppressOutput":true}"#
        );
        assert_eq!(
            s(Harness::Claude, "StopFailure"),
            r#"{"suppressOutput":true}"#
        );
        assert_eq!(s(Harness::Agy, "PreInvocation"), "{}");
        assert_eq!(s(Harness::Agy, "Stop"), r#"{"decision":"stop"}"#);
        // codex는 `Interrupt` 출력에서 모르는 칸을 거절한다(spec/03 10.3절).
        assert_eq!(s(Harness::Codex, "Interrupt"), "{}");
    }
}
