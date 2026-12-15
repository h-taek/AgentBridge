//! 기억 쓰기 명령(`memory add`·`update`·`delete`, spec/02 4.4절)의 본체. 인자 해석(argv)과 종료 코드는 CLI 명령(B4-2) 몫이다.
//!
//! 순서는 지금 TS(`agentCli/write.ts`)와 같다: 서브 세션 거절 → 인자 검사 → 세션 자리를 모르면 거절 → 기억 줄 안에서 쓰기 →
//! `memory.changed`. 거절은 아무것도 쓰지 않는다.

use std::path::{Path, PathBuf};

use super::store::{self, AddInput, Patch, Side};
use super::validate;
use crate::core::Core;
use crate::error::CoreError;
use crate::fsutil::now_iso;
use crate::paths::Paths;
use crate::protocol::Event;
use crate::types::MemoryScope;

pub const SUB_REFUSAL: &str = "서브 세션은 기억을 쓰지 않는다. 보고 끝 'To remember'에 적는다";
pub const NO_SESSION_REFUSAL: &str =
    "이 세션의 자리를 알 수 없어 쓰기를 넘기지 못했다. 앱 안에서 부른다.";
pub const SCOPE_MISSING: &str = "--scope가 없다. global(모든 프로젝트) 또는 project(이 저장소)다";
pub const NO_PROJECT_SIDE: &str = "이 워크스페이스의 프로젝트 기억 자리를 찾을 수 없다";

/// CLI에서 받은 칸. 주지 않은 칸은 `None`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WriteFields {
    pub name: Option<String>,
    pub description: Option<String>,
    pub memory_type: Option<String>,
    pub body: Option<String>,
}

/// 쓰기 요청. `scope`·`target`은 CLI 인자 그대로다(없으면 `None`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WriteRequest {
    Add {
        scope: Option<String>,
        fields: WriteFields,
    },
    Update {
        target: Option<String>,
        fields: WriteFields,
    },
    Delete {
        target: Option<String>,
    },
}

/// 부른 세션: CLI 연결의 `AGENTBRIDGE_WS_DIR`·`AGENTBRIDGE_WS_SESSION`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WriteCaller {
    pub workspace_dir: PathBuf,
    pub session_id: Option<String>,
}

/// 검사를 마친 쓰기.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Op {
    Add { scope: MemoryScope, input: AddInput },
    Update { target: String, patch: Patch },
    Delete { target: String },
}

/// 이 세션이 서브인가: 워크스페이스 폴더 `workspace.json`의 자기 세션 기록에 부모가 있다. 못 읽으면 메인으로 본다.
pub fn is_sub_session(workspace_dir: &Path, session_id: Option<&str>) -> bool {
    let Some(sid) = session_id.filter(|s| !s.is_empty() && !s.contains(['/', '\\'])) else {
        return false;
    };
    let Ok(map) = crate::workspace_store::read_raw(&workspace_dir.join("workspace.json")) else {
        return false;
    };
    map.get("sessions")
        .and_then(serde_json::Value::as_array)
        .and_then(|a| {
            a.iter()
                .find(|s| s.get("sessionId").and_then(serde_json::Value::as_str) == Some(sid))
        })
        .is_some_and(|s| crate::transcript::js::truthy(s.get("parentSessionId")))
}

fn checked<T>(
    v: Option<&String>,
    f: impl Fn(&str) -> Result<T, CoreError>,
) -> Result<Option<T>, CoreError> {
    v.map(|s| f(s)).transpose()
}

/// 인자 검사. `sides`는 이 워크스페이스에서 기억이 설 수 있는 자리다(전역은 늘 있다).
pub(crate) fn parse(req: WriteRequest, sides: &[Side]) -> Result<Op, CoreError> {
    match req {
        WriteRequest::Add { scope, fields } => {
            let scope = match scope.as_deref() {
                None => return Err(CoreError::invalid(SCOPE_MISSING)),
                Some("global") => MemoryScope::Global,
                Some("project") => MemoryScope::Project,
                Some(_) => return Err(CoreError::invalid("--scope는 global 또는 project다")),
            };
            if !sides.iter().any(|s| s.scope == scope) {
                return Err(CoreError::invalid(NO_PROJECT_SIDE));
            }
            let input = AddInput {
                name: validate::name(fields.name.as_deref().unwrap_or(""))?,
                description: validate::description(fields.description.as_deref().unwrap_or(""))?,
                memory_type: validate::memory_type(fields.memory_type.as_deref())?,
                body: validate::body(fields.body.as_deref().unwrap_or(""))?,
            };
            Ok(Op::Add { scope, input })
        }
        WriteRequest::Update { target, fields } => {
            let target = target_name("update", target)?;
            let patch = Patch {
                name: checked(fields.name.as_ref(), validate::name)?,
                description: checked(fields.description.as_ref(), validate::description)?,
                memory_type: checked(fields.memory_type.as_ref(), |s| {
                    validate::memory_type(Some(s))
                })?,
                body: checked(fields.body.as_ref(), validate::body)?,
            };
            if patch == Patch::default() {
                return Err(CoreError::invalid(
                    "memory update에 바꿀 칸이 없다 (--name, --description, --type, --body)",
                ));
            }
            Ok(Op::Update { target, patch })
        }
        WriteRequest::Delete { target } => Ok(Op::Delete {
            target: target_name("delete", target)?,
        }),
    }
}

fn target_name(op: &str, target: Option<String>) -> Result<String, CoreError> {
    let t = crate::transcript::js::trim(target.as_deref().unwrap_or("")).to_owned();
    if t.is_empty() {
        return Err(CoreError::invalid(format!(
            "memory {op}에는 기억 이름이 온다"
        )));
    }
    Ok(t)
}

/// 검사를 마친 쓰기를 한다. 기억 줄을 쥔 채 부른다. 성공 문구를 돌려준다.
pub(crate) fn apply(paths: &Paths, sides: &[Side], op: Op, now: &str) -> Result<String, CoreError> {
    match op {
        Op::Add { scope, input } => {
            let side = sides
                .iter()
                .find(|s| s.scope == scope)
                .ok_or_else(|| CoreError::invalid(NO_PROJECT_SIDE))?;
            store::add(paths, side, sides, &input, now)?;
            Ok(format!("기억을 썼다 ({}, {}).", input.name, side.label()))
        }
        Op::Update { target, patch } => {
            let (side, name) = store::update(paths, sides, &target, &patch)?;
            let renamed = if name != target {
                format!(" → {name}")
            } else {
                String::new()
            };
            Ok(format!(
                "기억을 고쳤다 ({target}{renamed}, {}).",
                side.label()
            ))
        }
        Op::Delete { target } => {
            let side = store::delete(paths, sides, &target)?;
            Ok(format!("기억을 지웠다 ({target}, {}).", side.label()))
        }
    }
}

/// `memory add`·`update`·`delete`. 성공하면 성공 문구(`기억을 썼다 (…)` 등)를 돌려주고 `memory.changed`를 보낸다.
///
/// 오류의 `kind`: 거절은 `invalid`(인자·이름 겹침), `not-allowed`(서브 세션, 세션 자리 모름), `not-found`(없는 이름)이고
/// 아무것도 쓰지 않는다. 파일을 쓰다 실패하면 `failed`.
pub async fn write(
    core: &Core,
    caller: &WriteCaller,
    req: WriteRequest,
) -> Result<String, CoreError> {
    write_with_hook(core, caller, req, async {}).await
}

/// `write`와 같고, 프로젝트 키를 정한 직후 쓰기 전에 `after_key`를 기다린다(시험의 교차 장벽).
pub(crate) async fn write_with_hook(
    core: &Core,
    caller: &WriteCaller,
    req: WriteRequest,
    after_key: impl std::future::Future<Output = ()>,
) -> Result<String, CoreError> {
    if is_sub_session(&caller.workspace_dir, caller.session_id.as_deref()) {
        return Err(CoreError::not_allowed(SUB_REFUSAL));
    }
    let no_session = caller.session_id.as_deref().is_none_or(str::is_empty);
    // 키 계산·이전과 쓰기를 같은 기억 줄 안에서 한다(그사이 다른 작업이 프로필을 옮기지 못한다).
    let out = super::in_lane(core, &caller.workspace_dir, |paths, project| async move {
        let sides = super::sides_with(project);
        after_key.await;
        let op = parse(req, &sides)?;
        if no_session {
            return Err(CoreError::not_allowed(NO_SESSION_REFUSAL));
        }
        apply(&paths, &sides, op, &now_iso())
    })
    .await??;
    core.emit_all(Event::MemoryChanged);
    Ok(out)
}
