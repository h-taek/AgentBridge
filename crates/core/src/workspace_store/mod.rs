//! `workspace.json`(워크스페이스 메타 + 세션 명부)의 유일한 읽기·쓰기. `SessionDirectory` 구현,
//! `host.workspaces.set`·`workspace.rename`·`workspace.delete`·`workspace.list`(spec/03 3.3절).
//!
//! 파일은 `serde_json::Value`(키 순서 보존)로 들고 고치는 칸만 건드린다. 모르는 칸과 칸 순서가 그대로 남아야
//! 지금 TS가 쓰던 파일과 바이트가 같다(2칸 들여쓰기, 끝 개행 없음). 쓰기는 워크스페이스 줄 안에서 한다.
//!
//! 다른 작업이 쓰는 공개 함수(B3-2·B4-1·2-2·2-3):
//! - 줄을 잡고 읽고-고치고-쓰는 것: [`mutate`], [`add_session`], [`update_session`], [`delete_session`], [`rename_workspace`]
//!   (워크스페이스 줄을 쥔 채 부르면 `failed`다).
//! - 이미 워크스페이스 줄을 쥔 호출자용: [`read_workspace`] → [`WorkspaceDoc`]의 메서드 → [`write_workspace`].
//! - 줄 없이 읽기: [`read_workspace`], [`list_sessions`], [`get_session`], [`list_workspaces`].

mod release;

use release::Releases;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde_json::{Map, Value, json};

use crate::contracts::SessionDirectory;
use crate::core::Core;
use crate::error::{CoreError, ErrorKind};
use crate::fsutil::{atomic_write, now_iso};
use crate::harness::Harness;
use crate::paths::Paths;
use crate::protocol::{Event, HostWorkspace, KindMessage, WorkspaceRef, methods};
use crate::registry::{BoxFuture, Registry};
use crate::types::{AgentRole, FolderMark, SessionKind, SessionMeta};
use crate::workspace_id::{canonical_workspace_path, is_safe_segment, workspace_id};

pub fn register(r: &mut Registry) {
    r.provide_session_directory(Arc::new(WorkspaceSessions));

    let releases = Releases::default();
    let waiting = releases.clone();
    r.on_host_detached(move |_core, host| {
        let waiting = waiting.clone();
        async move { waiting.drop_host(&host) }
    });
    let answers = releases.clone();
    r.handle::<methods::WorkspaceReleased, _, _>(move |ctx, p| {
        let answers = answers.clone();
        async move {
            let host = ctx
                .conn
                .host_id
                .ok_or_else(|| CoreError::not_allowed("화면 연결만 워크스페이스를 닫는다"))?;
            answers.answer(&host, p);
            Ok(crate::protocol::Empty {})
        }
    });

    r.handle::<methods::HostWorkspacesSet, _, _>(|ctx, p| async move {
        let core = ctx.core.clone();
        let host_id = ctx
            .conn
            .host_id
            .clone()
            .ok_or_else(|| CoreError::not_allowed("화면 연결만 워크스페이스를 알릴 수 있다"))?;
        let (entries, ids) = set_workspaces(&core, p.workspaces, p.known).await;
        core.set_host_workspaces(&host_id, ids).await;
        Ok(crate::protocol::HostWorkspacesSetResult {
            workspaces: entries,
        })
    });

    r.handle::<methods::WorkspaceRename, _, _>(|ctx, p| async move {
        if p.title.trim().is_empty() {
            return Err(
                CoreError::invalid("빈 이름은 저장하지 않는다").with_text("rename.empty", [])
            );
        }
        rename_workspace(&ctx.core, &p.workspace_id, &p.title).await?;
        ctx.core.session_meta_changed(&p.workspace_id);
        Ok(crate::protocol::Empty {})
    });

    r.handle::<methods::WorkspaceList, _, _>(|ctx, _p| async move {
        let core = ctx.core.clone();
        let paths = ctx.core.paths().clone();
        let entries = tokio::task::spawn_blocking(move || list_workspaces(&paths))
            .await
            .map_err(|e| CoreError::failed(e.to_string()))?;
        Ok(crate::protocol::WorkspaceListResult {
            workspaces: entries
                .into_iter()
                .filter(|w| w.dir_id == w.workspace_id && !w.workspace_path.is_empty())
                // 지우는 중인 것은 주지 않는다. 방금 그것을 닫은 화면이 목록에 다시 넣는다.
                .filter(|w| !core.workspace_deleting(&w.workspace_id))
                .map(|w| crate::protocol::WorkspaceInfo {
                    workspace_id: w.workspace_id,
                    title: w.title,
                    workspace_path: w.workspace_path,
                })
                .collect(),
        })
    });

    r.handle::<methods::WorkspaceDelete, _, _>(move |ctx, p| {
        let releases = releases.clone();
        async move {
            delete_workspace(
                &ctx.core,
                &releases,
                &p.workspace_id,
                ctx.conn.host_id.as_deref(),
            )
            .await?;
            Ok(crate::protocol::Empty {})
        }
    });

    // 소켓을 열기 전: 폴더 표지가 빈 워크스페이스를 채운다(spec/02 2.6절). 치명적이지 않다.
    r.on_startup(|core: Core| async move {
        if core.readonly_reason().is_some() {
            return Ok(());
        }
        backfill_folder_marks(&core).await;
        Ok(())
    });
}

// ─── 세션 명부 trait 구현 ───

struct WorkspaceSessions;

impl SessionDirectory for WorkspaceSessions {
    fn exists(
        &self,
        core: Core,
        workspace_id: String,
        session_id: String,
    ) -> BoxFuture<'static, bool> {
        Box::pin(async move {
            if !is_safe_segment(&workspace_id) {
                return false;
            }
            read_raw(&core.paths().workspace_json(&workspace_id))
                .ok()
                .and_then(|m| m.get("sessions").and_then(Value::as_array).cloned())
                .is_some_and(|a| {
                    a.iter().any(|s| {
                        s.get("sessionId").and_then(Value::as_str) == Some(session_id.as_str())
                    })
                })
        })
    }
}

// ─── 파일 읽기·쓰기 ───

/// 하이픈 넣은 UUID(세션 id, claude 하니스 세션 id의 형식)인가.
pub fn is_uuid(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 36
        && b.iter().enumerate().all(|(i, c)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                *c == b'-'
            } else {
                c.is_ascii_hexdigit()
            }
        })
}

fn check_id(ws: &str) -> Result<(), CoreError> {
    if is_safe_segment(ws) {
        Ok(())
    } else {
        Err(CoreError::invalid(format!(
            "워크스페이스 id가 틀렸다: {ws:?}"
        )))
    }
}

/// 파일 그대로의 JSON 객체. 없으면 `not-found`, 깨졌으면 `failed`.
pub fn read_raw(path: &Path) -> Result<Map<String, Value>, CoreError> {
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Err(CoreError::not_found(format!("{}가 없다", path.display())));
        }
        Err(e) => return Err(e.into()),
    };
    match serde_json::from_str::<Value>(&text) {
        Ok(Value::Object(m)) => Ok(m),
        Ok(_) => Err(CoreError::failed(format!(
            "{}가 객체가 아니다",
            path.display()
        ))),
        Err(e) => Err(CoreError::failed(format!(
            "{}를 읽지 못했다: {e}",
            path.display()
        ))),
    }
}

/// 2칸 들여쓰기, 끝 개행 없음으로 원자 쓰기.
pub fn write_raw(path: &Path, map: &Map<String, Value>) -> Result<(), CoreError> {
    let text = serde_json::to_string_pretty(map)?;
    atomic_write(path, text.as_bytes())?;
    Ok(())
}

/// 메모리에 읽은 `workspace.json`. 칸 순서와 모르는 칸을 그대로 둔다.
#[derive(Debug, Clone, PartialEq)]
pub struct WorkspaceDoc {
    pub map: Map<String, Value>,
    /// 옛 형식(`workspaceId` 없음)을 메모리에서 고쳤다. 쓰면 디스크도 고쳐진다.
    pub repaired: bool,
}

/// 새 세션 하나(`SessionMeta` 칸). 서브는 레코드를 먼저 쓰고 띄우므로 부모·이름은 처음부터 넣는다.
#[derive(Debug, Clone)]
pub struct SessionInit {
    pub session_id: String,
    /// 하니스. 셸 세션은 `None`(`model: null`).
    pub model: Option<Harness>,
    pub kind: SessionKind,
    pub shell: Option<String>,
    pub parent_session_id: Option<String>,
    pub agent_name: Option<String>,
    pub agent_role: Option<AgentRole>,
    /// 격리 서브(worktree)다.
    pub isolated: bool,
    pub sub_model: Option<String>,
    pub sub_effort: Option<String>,
    pub title: Option<String>,
    pub pending_harness_title: Option<String>,
    pub launch_args: Vec<String>,
}

impl SessionInit {
    pub fn new(session_id: impl Into<String>, model: Harness, kind: SessionKind) -> Self {
        SessionInit {
            session_id: session_id.into(),
            model: Some(model),
            kind,
            shell: None,
            parent_session_id: None,
            agent_name: None,
            agent_role: None,
            isolated: false,
            sub_model: None,
            sub_effort: None,
            title: None,
            pending_harness_title: None,
            launch_args: vec![],
        }
    }

    /// 셸 세션(하니스 없음, `model: null`).
    pub fn shell(session_id: impl Into<String>, shell: Option<String>) -> Self {
        SessionInit {
            model: None,
            shell,
            ..SessionInit::new(session_id, Harness::Claude, SessionKind::Shell)
        }
    }
}

/// 세션 칸 고치기. `Option<Option<T>>`는 바깥 `None` = 건드리지 않음, `Some(None)` = 칸을 지움(`closedAt`·`modelSessionId`는 `null`로 씀).
#[derive(Debug, Clone, Default)]
pub struct SessionPatch {
    pub model_session_id: Option<Option<String>>,
    /// 목록 전체를 이 값으로 바꾼다.
    pub prior_model_session_ids: Option<Vec<String>>,
    pub hermes_home: Option<String>,
    pub closed_at: Option<Option<String>>,
    pub title: Option<Option<String>>,
    pub pending_harness_title: Option<Option<String>>,
    pub last_chatted_at: Option<String>,
    pub parent_session_id: Option<Option<String>>,
    pub last_opened_at: Option<String>,
    pub agent_name: Option<Option<String>>,
    pub cleaned_at: Option<String>,
    pub merged_at: Option<String>,
    pub round_kept_at: Option<String>,
    pub board_hidden_at: Option<Option<String>>,
    pub pinned_at: Option<Option<String>>,
}

fn set_or_remove(
    m: &mut Map<String, Value>,
    key: &str,
    v: &Option<Option<String>>,
    null_on_clear: bool,
) {
    match v {
        None => {}
        Some(Some(x)) => {
            m.insert(key.to_owned(), Value::String(x.clone()));
        }
        Some(None) if null_on_clear => {
            m.insert(key.to_owned(), Value::Null);
        }
        Some(None) => {
            m.shift_remove(key);
        }
    }
}

impl SessionPatch {
    fn apply(&self, m: &mut Map<String, Value>) {
        set_or_remove(m, "modelSessionId", &self.model_session_id, true);
        if let Some(ids) = &self.prior_model_session_ids {
            m.insert("priorModelSessionIds".into(), json!(ids));
        }
        if let Some(x) = &self.hermes_home {
            m.insert("hermesHome".into(), json!(x));
        }
        set_or_remove(m, "closedAt", &self.closed_at, true);
        set_or_remove(m, "title", &self.title, false);
        set_or_remove(m, "pendingHarnessTitle", &self.pending_harness_title, false);
        if let Some(x) = &self.last_chatted_at {
            m.insert("lastChattedAt".into(), json!(x));
        }
        set_or_remove(m, "parentSessionId", &self.parent_session_id, false);
        if let Some(x) = &self.last_opened_at {
            m.insert("lastOpenedAt".into(), json!(x));
        }
        set_or_remove(m, "agentName", &self.agent_name, false);
        if let Some(x) = &self.cleaned_at {
            m.insert("cleanedAt".into(), json!(x));
        }
        if let Some(x) = &self.merged_at {
            m.insert("mergedAt".into(), json!(x));
        }
        if let Some(x) = &self.round_kept_at {
            m.insert("roundKeptAt".into(), json!(x));
        }
        set_or_remove(m, "boardHiddenAt", &self.board_hidden_at, false);
        set_or_remove(m, "pinnedAt", &self.pinned_at, false);
    }
}

impl WorkspaceDoc {
    pub fn workspace_id(&self) -> Option<&str> {
        self.map.get("workspaceId").and_then(Value::as_str)
    }
    pub fn workspace_path(&self) -> Option<&str> {
        self.map.get("workspacePath").and_then(Value::as_str)
    }
    pub fn title(&self) -> Option<&str> {
        self.map.get("title").and_then(Value::as_str)
    }
    pub fn folder_mark(&self) -> Option<FolderMark> {
        self.map
            .get("folderMark")
            .and_then(|v| serde_json::from_value(v.clone()).ok())
    }

    fn sessions_mut(&mut self) -> &mut Vec<Value> {
        if !matches!(self.map.get("sessions"), Some(Value::Array(_))) {
            self.map.insert("sessions".into(), Value::Array(vec![]));
        }
        match self.map.get_mut("sessions") {
            Some(Value::Array(a)) => a,
            _ => unreachable!(),
        }
    }

    /// 세션 명부(읽을 수 없는 줄은 건너뛴다).
    pub fn sessions(&self) -> Vec<SessionMeta> {
        self.map
            .get("sessions")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(|v| match serde_json::from_value::<SessionMeta>(v.clone()) {
                        Ok(m) => Some(m),
                        Err(e) => {
                            tracing::warn!(
                                "workspace_store: 읽을 수 없는 세션 줄을 건너뛴다 — {e}"
                            );
                            None
                        }
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    pub fn touch(&mut self, now: &str) {
        self.map.insert("updatedAt".into(), json!(now));
    }

    pub fn set_title(&mut self, title: &str, now: &str) {
        self.map.insert("title".into(), json!(title));
        self.touch(now);
    }

    pub fn set_folder_mark(&mut self, mark: &FolderMark, now: &str) {
        self.map.insert(
            "folderMark".into(),
            serde_json::to_value(mark).expect("folderMark"),
        );
        self.touch(now);
    }

    /// 세션을 더한다. 같은 id가 이미 있으면 더하지 않고 기존 줄을 돌려준다(다시 등록해도 같다). `(줄, 새로 더했는가)`.
    pub fn add_session(
        &mut self,
        init: &SessionInit,
        now: &str,
    ) -> Result<(SessionMeta, bool), CoreError> {
        if !is_uuid(&init.session_id) {
            return Err(CoreError::invalid(format!(
                "세션 id가 틀렸다: {:?}",
                init.session_id
            )));
        }
        let dup = self
            .sessions_mut()
            .iter()
            .find(|v| v.get("sessionId").and_then(Value::as_str) == Some(init.session_id.as_str()));
        if let Some(v) = dup {
            let m = serde_json::from_value(v.clone())
                .map_err(|e| CoreError::failed(format!("세션 줄을 읽지 못했다: {e}")))?;
            return Ok((m, false));
        }
        let mut m = Map::new();
        m.insert("sessionId".into(), json!(init.session_id));
        m.insert("model".into(), json!(init.model.map(Harness::as_str)));
        m.insert("modelSessionId".into(), Value::Null);
        m.insert("createdAt".into(), json!(now));
        m.insert("closedAt".into(), Value::Null);
        m.insert(
            "kind".into(),
            json!(match init.kind {
                SessionKind::Cli => "cli",
                SessionKind::Shell => "shell",
            }),
        );
        let opt = [
            ("shell", &init.shell),
            ("parentSessionId", &init.parent_session_id),
            ("agentName", &init.agent_name),
            ("subModel", &init.sub_model),
            ("subEffort", &init.sub_effort),
            ("title", &init.title),
            ("pendingHarnessTitle", &init.pending_harness_title),
        ];
        for (k, v) in opt {
            if let Some(x) = v.as_ref().filter(|x| !x.is_empty()) {
                m.insert(k.into(), json!(x));
            }
        }
        if let Some(r) = init.agent_role {
            m.insert("agentRole".into(), json!(r));
        }
        if init.isolated {
            m.insert("isolated".into(), json!(true));
        }
        if !init.launch_args.is_empty() {
            m.insert("launchArgs".into(), json!(init.launch_args));
        }
        let meta: SessionMeta = serde_json::from_value(Value::Object(m.clone()))
            .map_err(|e| CoreError::failed(format!("세션 줄을 만들지 못했다: {e}")))?;
        self.sessions_mut().push(Value::Object(m));
        self.touch(now);
        Ok((meta, true))
    }

    /// 세션 칸을 고친다. 없으면 `not-found`.
    pub fn update_session(
        &mut self,
        session_id: &str,
        patch: &SessionPatch,
        now: &str,
    ) -> Result<(), CoreError> {
        let target = self
            .sessions_mut()
            .iter_mut()
            .find(|v| v.get("sessionId").and_then(Value::as_str) == Some(session_id));
        match target {
            Some(Value::Object(m)) => patch.apply(m),
            _ => {
                return Err(CoreError::not_found(format!("세션이 없다: {session_id}"))
                    .with_text("session.not-found", []));
            }
        }
        self.touch(now);
        Ok(())
    }

    /// 세션과 그 자식·손자 줄을 지운다(부모만 지우면 부모 없는 줄이 남는다). 지운 줄을 돌려준다. 없으면 빈 목록이고 아무것도 바꾸지 않는다.
    pub fn delete_session_tree(&mut self, session_id: &str, now: &str) -> Vec<SessionMeta> {
        let sessions = self.sessions_mut().clone();
        let id_of = |v: &Value| {
            v.get("sessionId")
                .and_then(Value::as_str)
                .map(str::to_owned)
        };
        if !sessions
            .iter()
            .any(|v| id_of(v).as_deref() == Some(session_id))
        {
            return vec![];
        }
        let mut gone = std::collections::BTreeSet::from([session_id.to_owned()]);
        loop {
            let before = gone.len();
            for v in &sessions {
                let parent = v.get("parentSessionId").and_then(Value::as_str);
                if let (Some(p), Some(id)) = (parent, id_of(v))
                    && gone.contains(p)
                {
                    gone.insert(id);
                }
            }
            if gone.len() == before {
                break;
            }
        }
        let deleted: Vec<SessionMeta> = sessions
            .iter()
            .filter(|v| id_of(v).is_some_and(|i| gone.contains(&i)))
            .filter_map(|v| serde_json::from_value(v.clone()).ok())
            .collect();
        self.sessions_mut()
            .retain(|v| !id_of(v).is_some_and(|i| gone.contains(&i)));
        let primary_gone = self
            .map
            .get("primarySessionId")
            .and_then(Value::as_str)
            .is_some_and(|p| gone.contains(p));
        if primary_gone {
            self.map.insert("primarySessionId".into(), Value::Null);
        }
        self.touch(now);
        deleted
    }
}

fn str_of(m: &Map<String, Value>, k: &str) -> Option<String> {
    m.get(k).and_then(Value::as_str).map(str::to_owned)
}

/// 옛 `sessions.json`(분리 형식)을 세션 줄로 바꾼다. 파일이 없으면 빈 목록이다. 읽지 못했거나 JSON이 깨졌으면 `Err` —
/// 빈 명부로 흡수를 확정하면 원본이 복구돼도 세션이 돌아오지 않으므로 호출한 쪽이 흡수를 미룬다.
fn read_legacy_sessions(dir: &Path, now: &str) -> Result<Vec<Value>, CoreError> {
    let p = dir.join("sessions.json");
    let text = match std::fs::read_to_string(&p) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(vec![]),
        Err(e) => {
            return Err(CoreError::failed(format!(
                "{}를 읽지 못해 옛 세션 흡수를 미룬다: {e}",
                p.display()
            )));
        }
    };
    let items = match serde_json::from_str::<Value>(&text) {
        Ok(Value::Array(items)) => items,
        // 배열이 아닌 JSON은 TS처럼 빈 목록으로 본다.
        Ok(_) => return Ok(vec![]),
        Err(e) => {
            return Err(CoreError::failed(format!(
                "{}가 깨져 옛 세션 흡수를 미룬다: {e}",
                p.display()
            )));
        }
    };
    let mut out = vec![];
    for item in items {
        let Value::Object(s) = item else { continue };
        let Some(sid) = str_of(&s, "sessionId").filter(|x| is_uuid(x)) else {
            continue;
        };
        let Some(model) = str_of(&s, "model") else {
            continue;
        };
        let mut m = Map::new();
        m.insert("sessionId".into(), json!(sid));
        m.insert("model".into(), json!(model));
        m.insert(
            "modelSessionId".into(),
            s.get("modelSessionId")
                .filter(|v| v.is_string())
                .cloned()
                .unwrap_or(Value::Null),
        );
        m.insert(
            "createdAt".into(),
            json!(str_of(&s, "createdAt").unwrap_or_else(|| now.to_owned())),
        );
        m.insert(
            "closedAt".into(),
            if s.get("active") == Some(&Value::Bool(false)) {
                json!(now)
            } else {
                Value::Null
            },
        );
        if let Some(n) = str_of(&s, "name") {
            m.insert("title".into(), json!(n));
        }
        m.insert("kind".into(), json!("cli"));
        if let Some(l) = str_of(&s, "lastActiveAt") {
            m.insert("lastChattedAt".into(), json!(l));
        }
        out.push(Value::Object(m));
    }
    Ok(out)
}

/// `workspace.json`을 읽는다(쓰지 않는다). 옛 형식이면 메모리에서 고치고 `repaired`를 켠다.
pub fn read_workspace(paths: &Paths, ws: &str, now: &str) -> Result<WorkspaceDoc, CoreError> {
    check_id(ws)?;
    let mut parsed = read_raw(&paths.workspace_json(ws))?;
    let has_id = parsed
        .get("workspaceId")
        .and_then(Value::as_str)
        .is_some_and(|s| !s.is_empty());
    if !has_id {
        let legacy = read_legacy_sessions(&paths.workspace_dir(ws), now)?;
        let folder = str_of(&parsed, "workspacePath");
        let first_created = legacy.first().and_then(|v| v.get("createdAt")).cloned();
        let primary = legacy
            .iter()
            .find(|v| v.get("closedAt") == Some(&Value::Null))
            .or(legacy.first())
            .and_then(|v| v.get("sessionId").cloned())
            .unwrap_or(Value::Null);
        let mut m = Map::new();
        m.insert("workspaceId".into(), json!(ws));
        m.insert(
            "title".into(),
            json!(str_of(&parsed, "title").unwrap_or_else(|| match &folder {
                Some(f) => f.rsplit('/').next().unwrap_or("").to_owned(),
                None => format!("Workspace {}", ws.chars().take(8).collect::<String>()),
            })),
        );
        m.insert(
            "createdAt".into(),
            parsed
                .get("createdAt")
                .filter(|v| v.is_string())
                .cloned()
                .or(first_created)
                .unwrap_or_else(|| json!(now)),
        );
        m.insert("updatedAt".into(), json!(now));
        m.insert("workspacePath".into(), json!(folder.unwrap_or_default()));
        m.insert("sessions".into(), Value::Array(legacy));
        m.insert("primarySessionId".into(), primary);
        m.insert("compactionInProgress".into(), Value::Null);
        if let Some(t) = parsed.get("codexHookTrust").filter(|v| !v.is_null()) {
            m.insert("codexHookTrust".into(), t.clone());
        }
        return Ok(WorkspaceDoc {
            map: m,
            repaired: true,
        });
    }
    if !matches!(parsed.get("sessions"), Some(Value::Array(_))) {
        parsed.insert("sessions".into(), Value::Array(vec![]));
    }
    for k in ["primarySessionId", "compactionInProgress"] {
        if parsed.get(k).is_none_or(Value::is_null) {
            parsed.insert(k.into(), Value::Null);
        }
    }
    Ok(WorkspaceDoc {
        map: parsed,
        repaired: false,
    })
}

/// 그 id의 `workspace.json`이 지금 있는가(읽지 않고 파일만 본다). 쓰기 줄 안에서 이동·삭제된 id로의 쓰기를 거르는 데 쓴다.
pub fn exists(paths: &Paths, ws: &str) -> bool {
    is_safe_segment(ws) && paths.workspace_json(ws).is_file()
}

/// 워크스페이스 줄을 쥔 채 쓴다.
pub fn write_workspace(paths: &Paths, ws: &str, doc: &WorkspaceDoc) -> Result<(), CoreError> {
    check_id(ws)?;
    write_raw(&paths.workspace_json(ws), &doc.map)
}

/// 워크스페이스 줄에서 읽고, `f`로 고치고, 쓴다. `f`가 실패하면 쓰지 않는다. `f`에 지금 시각(`now`)이 간다.
pub async fn mutate<T, F>(core: &Core, ws: &str, f: F) -> Result<T, CoreError>
where
    T: Send,
    F: FnOnce(&mut WorkspaceDoc, &str) -> Result<T, CoreError> + Send,
{
    check_id(ws)?;
    let paths = core.paths().clone();
    let ws_owned = ws.to_owned();
    core.queues()
        .workspace(ws)
        .run(move || async move {
            let now = now_iso();
            let mut doc = read_workspace(&paths, &ws_owned, &now)?;
            let out = f(&mut doc, &now)?;
            write_workspace(&paths, &ws_owned, &doc)?;
            Ok::<T, CoreError>(out)
        })
        .await?
}

/// 명부에 세션을 더하기 전에 [`mutate`] 안에서 부를 확인. 지우는 중인 워크스페이스에는 더하지 않는다.
pub fn refuse_while_deleting(
    core: &Core,
    ws: &str,
) -> impl FnOnce() -> Result<(), CoreError> + Send + 'static {
    let core = core.clone();
    let ws = ws.to_owned();
    move || {
        if core.workspace_deleting(&ws) {
            return Err(crate::core::deleting_error());
        }
        Ok(())
    }
}

/// 세션을 더하고 그 세션 폴더를 만든다. 같은 id가 있으면 기존 줄을 돌려준다.
pub async fn add_session(
    core: &Core,
    ws: &str,
    init: SessionInit,
) -> Result<SessionMeta, CoreError> {
    let dir = core.paths().session_dir(ws, &init.session_id);
    let refuse = refuse_while_deleting(core, ws);
    let (meta, added) = mutate(core, ws, move |doc, now| {
        refuse()?;
        let r = doc.add_session(&init, now)?;
        if r.1 {
            std::fs::create_dir_all(&dir)?;
        }
        Ok(r)
    })
    .await?;
    let _ = added;
    Ok(meta)
}

pub async fn update_session(
    core: &Core,
    ws: &str,
    session_id: &str,
    patch: SessionPatch,
) -> Result<(), CoreError> {
    let sid = session_id.to_owned();
    mutate(core, ws, move |doc, now| {
        doc.update_session(&sid, &patch, now)
    })
    .await
}

/// 세션과 자식·손자를 명부에서 지우고 그 세션 폴더를 지운다. 지운 줄을 돌려준다(하니스 쪽 정리는 부른 쪽 몫).
pub async fn delete_session(
    core: &Core,
    ws: &str,
    session_id: &str,
) -> Result<Vec<SessionMeta>, CoreError> {
    let sid = session_id.to_owned();
    let deleted = mutate(core, ws, move |doc, now| {
        Ok(doc.delete_session_tree(&sid, now))
    })
    .await?;
    for d in &deleted {
        if is_safe_segment(&d.session_id) {
            let _ = std::fs::remove_dir_all(core.paths().session_dir(ws, &d.session_id));
        }
    }
    Ok(deleted)
}

/// 워크스페이스의 Ergane 데이터를 모두 지운다(spec/02 6.1절 '프로젝트 삭제'): 그것을 연 다른 화면이 먼저 저장하고 닫게 한
/// 뒤, 세션을 하나씩 `session.delete`와 같이 지우고(하니스 쪽 대화 포함) 워크스페이스 폴더(`workspaces/<id>/`)를 지운다.
/// 사용자의 프로젝트 폴더는 건드리지 않는다. `caller`는 부른 화면이다(자기 탭은 스스로 닫는다).
/// 다른 화면이 저장하지 못했거나 답하지 않으면 아무것도 지우지 않는다.
/// 세션 하나가 실패하면 그 자리에서 멈추고 오류를 돌려준다(앞서 지운 세션은 지워진 채, 폴더는 남는다).
pub async fn delete_workspace(
    core: &Core,
    releases: &Releases,
    ws: &str,
    caller: Option<&str>,
) -> Result<(), CoreError> {
    check_id(ws)?;
    if let Some(reason) = core.readonly_reason() {
        return Err(CoreError::failed(reason));
    }
    if !exists(core.paths(), ws) {
        return Err(CoreError::not_found(format!("워크스페이스가 없다: {ws}"))
            .with_text("workspace.not-found", []));
    }
    // 여기서 놓일 때까지 이 워크스페이스에는 새 세션도 새 기록도 만들지 않는다.
    let _deleting = core.begin_workspace_delete(ws)?;
    releases.release(core, ws, caller).await?;
    // 메인 세션부터 지운다(서브는 부모와 함께 지워진다). 지운 뒤 명부를 다시 읽어 남은 것이 없을 때까지.
    loop {
        let sessions = list_sessions(core.paths(), ws)?;
        let ids: std::collections::HashSet<&str> =
            sessions.iter().map(|s| s.session_id.as_str()).collect();
        let Some(top) = sessions.iter().find(|s| {
            s.parent_session_id
                .as_deref()
                .is_none_or(|p| p == s.session_id || !ids.contains(p))
        }) else {
            break;
        };
        crate::harness_delete::delete_session(core, &top.session_id).await?;
    }
    core.graph().leave(ws).await;
    let dir = core.paths().workspace_dir(ws);
    core.queues()
        .workspace(ws)
        .run(move || async move {
            match std::fs::remove_dir_all(&dir) {
                Ok(()) => Ok(()),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                Err(e) => Err(CoreError::failed(format!(
                    "워크스페이스 폴더를 지우지 못했다: {e}"
                ))),
            }
        })
        .await??;
    // 같은 폴더를 다시 열면 새 워크스페이스처럼 최초 초기화를 다시 돌린다.
    core.forget_workspace_registration(ws);
    core.monitors().forget(ws);
    // 이 워크스페이스를 보던 패널(IDE의 메모리 패널 등)이 다시 읽는다. 세션이 없던 프로젝트는 여기가 유일한 알림이다.
    core.emit_all(Event::SessionsChanged(WorkspaceRef {
        workspace_id: ws.to_owned(),
    }));
    core.emit_all(Event::ContextChanged(WorkspaceRef {
        workspace_id: ws.to_owned(),
    }));
    // 지우는 사이에 새로 붙어 이 워크스페이스를 알린 화면도 닫게 한다.
    releases.tell_gone(core, ws, caller);
    Ok(())
}

/// 워크스페이스 제목을 바꾼다(폴더 이름은 그대로).
pub async fn rename_workspace(core: &Core, ws: &str, title: &str) -> Result<(), CoreError> {
    let title = title.to_owned();
    mutate(core, ws, move |doc, now| {
        doc.set_title(&title, now);
        Ok(())
    })
    .await
}

pub fn list_sessions(paths: &Paths, ws: &str) -> Result<Vec<SessionMeta>, CoreError> {
    Ok(read_workspace(paths, ws, &now_iso())?.sessions())
}

pub fn get_session(paths: &Paths, ws: &str, session_id: &str) -> Result<SessionMeta, CoreError> {
    list_sessions(paths, ws)?
        .into_iter()
        .find(|s| s.session_id == session_id)
        .ok_or_else(|| {
            CoreError::not_found(format!("세션이 없다: {session_id}"))
                .with_text("session.not-found", [])
        })
}

// ─── 목록 ───

#[derive(Debug, Clone, PartialEq)]
pub struct WorkspaceListEntry {
    /// 디스크의 폴더 이름(물리 id). 이어받기가 중간에 끊기면 메타의 `workspace_id`와 다를 수 있다.
    pub dir_id: String,
    /// 메타에 적힌 id.
    pub workspace_id: String,
    pub title: String,
    pub updated_at: String,
    pub workspace_path: String,
    pub folder_mark: Option<FolderMark>,
}

/// 저장된 워크스페이스 전부(깨진 것은 건너뛴다). 최근에 바뀐 것이 먼저.
pub fn list_workspaces(paths: &Paths) -> Vec<WorkspaceListEntry> {
    let Ok(rd) = std::fs::read_dir(paths.workspaces_dir()) else {
        return vec![];
    };
    let now = now_iso();
    let mut out: Vec<WorkspaceListEntry> = vec![];
    for e in rd.flatten() {
        let id = e.file_name().to_string_lossy().into_owned();
        if !is_safe_segment(&id) || id.starts_with('.') {
            continue;
        }
        let Ok(doc) = read_workspace(paths, &id, &now) else {
            continue;
        };
        out.push(WorkspaceListEntry {
            dir_id: id.clone(),
            workspace_id: doc.workspace_id().unwrap_or(&id).to_owned(),
            title: doc.title().unwrap_or_default().to_owned(),
            updated_at: doc
                .map
                .get("updatedAt")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
            workspace_path: doc.workspace_path().unwrap_or_default().to_owned(),
            folder_mark: doc.folder_mark(),
        });
    }
    out.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
    out
}

// ─── 폴더 표지 ───

/// 폴더의 장치 번호·inode·생성 시각(ns)을 10진 문자열로. 폴더가 아니거나 못 읽으면 `None`.
pub fn read_folder_mark(folder: &Path) -> Option<FolderMark> {
    use std::os::unix::fs::MetadataExt;
    let md = std::fs::metadata(folder).ok()?;
    if !md.is_dir() {
        return None;
    }
    #[cfg(target_os = "macos")]
    let birth_ns: i128 = {
        use std::os::macos::fs::MetadataExt as _;
        i128::from(md.st_birthtime()) * 1_000_000_000 + i128::from(md.st_birthtime_nsec())
    };
    #[cfg(not(target_os = "macos"))]
    let birth_ns: i128 = md
        .created()
        .ok()?
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?
        .as_nanos() as i128;
    Some(FolderMark {
        dev: md.dev().to_string(),
        ino: md.ino().to_string(),
        birthtime_ns: birth_ns.to_string(),
    })
}

/// 저장된 경로가 살아 있고 표지가 비어 있는 워크스페이스에 표지를 채운다. 개별 실패는 나머지를 막지 않는다.
pub async fn backfill_folder_marks(core: &Core) {
    let paths = core.paths().clone();
    let entries = tokio::task::spawn_blocking(move || list_workspaces(&paths))
        .await
        .unwrap_or_default();
    for e in entries {
        if e.folder_mark.is_some() || e.workspace_path.is_empty() {
            continue;
        }
        let Some(mark) = read_folder_mark(Path::new(&e.workspace_path)) else {
            continue;
        };
        if let Err(err) = mutate(core, &e.workspace_id, move |doc, now| {
            doc.set_folder_mark(&mark, now);
            Ok(())
        })
        .await
        {
            tracing::warn!(
                "workspace_store: 폴더 표지 채우기 실패 ({}): {err}",
                e.workspace_id
            );
        }
    }
}

// ─── 등록(host.workspaces.set) ───

/// 막 만든 워크스페이스의 `workspace.json`(칸 순서가 지금 TS와 같다).
pub fn new_doc(id: &str, canonical: &str, now: &str) -> WorkspaceDoc {
    let mut m = Map::new();
    m.insert("workspaceId".into(), json!(id));
    let title = base_of(canonical);
    m.insert(
        "title".into(),
        json!(if title.is_empty() {
            id.to_owned()
        } else {
            title
        }),
    );
    m.insert("createdAt".into(), json!(now));
    m.insert("updatedAt".into(), json!(now));
    m.insert("workspacePath".into(), json!(canonical));
    m.insert("sessions".into(), Value::Array(vec![]));
    m.insert("primarySessionId".into(), Value::Null);
    m.insert("compactionInProgress".into(), Value::Null);
    WorkspaceDoc {
        map: m,
        repaired: false,
    }
}

/// 같은 id에 다른 폴더가 기록돼 있으면 거절한다(다이제스트 네 자가 부딪힌 경우).
fn assert_no_digest_collision(path: &Path, id: &str, canonical: &str) -> Result<(), CoreError> {
    let Ok(raw) = read_raw(path) else {
        return Ok(());
    };
    let Some(recorded) = raw
        .get("workspacePath")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    else {
        return Ok(());
    };
    let theirs = canonical_workspace_path(Path::new(recorded));
    if theirs == canonical {
        return Ok(());
    }
    Err(CoreError::failed(format!(
        "워크스페이스 폴더 \"{id}\"는 이미 {theirs}의 것이다. {canonical}와 나눠 쓰지 않는다. \
         두 프로젝트 폴더 중 하나의 이름을 바꿔 다이제스트를 다르게 하라."
    ))
    .with_text("workspace.same-id", []))
}

fn base_of(p: &str) -> String {
    p.trim_end_matches('/')
        .rsplit('/')
        .next()
        .unwrap_or("")
        .to_owned()
}

/// 폴더 하나를 등록한다: 이어받기 → `workspace.json` 만들기(없을 때) → 폴더 표지 갱신 → 최초 초기화 처리기.
/// 같은 폴더를 동시에 알려도 워크스페이스 줄에서 차례로 돌아 id는 하나다. 읽기 전용 core에서는 부르지 않는다.
/// 화면이 이미 알고 있던(`known`) 워크스페이스가 저장소에 없으면 지운 것이라 다시 만들지 않고 거짓이다.
/// 지우는 중이면 아무것도 쓰지 않는다.
async fn register_folder(
    core: &Core,
    canonical: &str,
    id: &str,
    known: bool,
) -> Result<bool, CoreError> {
    if known && !exists(core.paths(), id) {
        return Ok(false);
    }
    if core.workspace_deleting(id) {
        return Ok(true);
    }
    let paths = core.paths().clone();
    let canonical = canonical.to_owned();
    let id = id.to_owned();
    let core2 = core.clone();
    // 이어받기는 쓰기 줄을 직접 잡는다(옛 id 줄 → 놓고 → 새 id 줄, 기억 이동은 새 id 줄 안의 기억 줄). 줄을 쥐지 않은 채 부른다.
    let folder = PathBuf::from(&canonical);
    let deps = crate::takeover::SystemDeps::new(core.clone());
    if let crate::takeover::TakeoverResult::Failed { step, error } =
        crate::takeover::take_over_renamed_workspace(&paths, &folder, &deps).await
    {
        tracing::warn!("워크스페이스 이어받기 실패 ({step}): {error}");
    }
    core.queues()
        .workspace(&id)
        .run(move || async move {
            let json_path = paths.workspace_json(&id);
            let now = now_iso();
            // 줄을 기다리는 사이 지우기가 끝났거나 시작됐을 수 있다.
            if known && !json_path.exists() {
                return Ok(false);
            }
            if core2.workspace_deleting(&id) {
                return Ok(true);
            }
            if json_path.exists() {
                assert_no_digest_collision(&json_path, &id, &canonical)?;
            } else {
                std::fs::create_dir_all(paths.sessions_dir(&id))?;
                write_raw(&json_path, &new_doc(&id, &canonical, &now).map)?;
                tracing::info!("workspace_store: created id={id} for {canonical}");
            }
            // 표지 갱신(같으면 쓰지 않는다). 옛 형식이면 여기서 디스크도 고쳐진다.
            match read_workspace(&paths, &id, &now) {
                Ok(mut doc) => {
                    let mut dirty = doc.repaired;
                    if let Some(mark) = read_folder_mark(&folder)
                        && doc.folder_mark().as_ref() != Some(&mark)
                    {
                        doc.set_folder_mark(&mark, &now);
                        dirty = true;
                    }
                    if dirty && let Err(e) = write_workspace(&paths, &id, &doc) {
                        tracing::warn!("워크스페이스 표지 갱신 실패: {e}");
                    }
                }
                Err(e) => tracing::warn!("워크스페이스 표지 갱신 실패: {e}"),
            }
            if let Err(e) = core2.workspace_registered(&id, &folder).await {
                tracing::warn!("워크스페이스 초기화 처리기 실패({id}): {e}");
            }
            Ok::<bool, CoreError>(true)
        })
        .await?
}

/// `host.workspaces.set`의 본문. 항목마다 `{ path, workspaceId }` 또는 `{ path, workspaceId: null, error }`와,
/// 화면에 알릴 id 목록(중복 없음)을 돌려준다.
pub async fn set_workspaces(
    core: &Core,
    folders: Vec<String>,
    known: Vec<String>,
) -> (Vec<HostWorkspace>, Vec<String>) {
    let readonly = core.readonly_reason().is_some();
    let mut entries = vec![];
    let mut ids: Vec<String> = vec![];
    for path in folders {
        let err = |kind: ErrorKind, message: String| HostWorkspace {
            path: path.clone(),
            workspace_id: None,
            error: Some(KindMessage { kind, message }),
            deleted: false,
        };
        let raw = Path::new(&path);
        if !raw.is_absolute() {
            entries.push(err(
                ErrorKind::Invalid,
                format!("절대 경로가 아니다: {path}"),
            ));
            continue;
        }
        let canonical = canonical_workspace_path(raw);
        if let Some(why) = crate::guard_dirs::blocked_reason(
            &crate::workspace_id::resolve_lexical(raw),
            Path::new(&canonical),
            &core.home().home,
        ) {
            entries.push(err(
                ErrorKind::NotAllowed,
                format!("{why}는 워크스페이스로 쓸 수 없는 폴더다"),
            ));
            continue;
        }
        let id = workspace_id(Path::new(&canonical));
        if !readonly {
            match register_folder(core, &canonical, &id, known.contains(&id)).await {
                Ok(true) => {}
                Ok(false) => {
                    let why = err(ErrorKind::NotFound, format!("지운 프로젝트다: {path}"));
                    entries.push(HostWorkspace {
                        deleted: true,
                        ..why
                    });
                    continue;
                }
                Err(e) => {
                    entries.push(err(e.kind, e.message));
                    continue;
                }
            }
        }
        if !ids.contains(&id) {
            ids.push(id.clone());
        }
        entries.push(HostWorkspace {
            path,
            workspace_id: Some(id),
            error: None,
            deleted: false,
        });
        if !readonly {
            crate::attachments::on_workspace_opened(core, Path::new(&canonical)).await;
        }
    }
    (entries, ids)
}

#[cfg(test)]
mod tests {
    use super::*;

    const U1: &str = "11111111-1111-4111-8111-111111111111";
    const U2: &str = "22222222-2222-4222-8222-222222222222";
    const U3: &str = "33333333-3333-4333-8333-333333333333";
    const T: &str = "2026-01-01T00:00:00.000Z";

    fn doc() -> WorkspaceDoc {
        new_doc("p-1234", "/golden/p", T)
    }

    fn sub(id: &str, parent: &str) -> SessionInit {
        let mut i = SessionInit::new(id, Harness::Codex, SessionKind::Cli);
        i.parent_session_id = Some(parent.to_owned());
        i
    }

    // 잡는 결함: 같은 세션을 다시 등록하면 줄이 둘이 되거나 첫 등록의 값이 덮인다.
    #[test]
    fn add_session_is_idempotent_and_validates_id() {
        let mut d = doc();
        let init = SessionInit::new(U1, Harness::Claude, SessionKind::Cli);
        assert!(d.add_session(&init, T).unwrap().1);
        let mut again = init.clone();
        again.title = Some("다른 제목".into());
        let (m, added) = d.add_session(&again, "2026-02-02T00:00:00.000Z").unwrap();
        assert!(!added);
        assert_eq!(m.title, None);
        assert_eq!(d.sessions().len(), 1);
        let bad = SessionInit::new("../x", Harness::Claude, SessionKind::Cli);
        assert_eq!(d.add_session(&bad, T).unwrap_err().kind, ErrorKind::Invalid);
    }

    // 잡는 결함: 부모만 지워 부모 없는 서브 줄이 남거나, 기본 세션이 지워졌는데 primarySessionId가 남는다.
    #[test]
    fn delete_removes_descendants_and_clears_primary() {
        let mut d = doc();
        d.add_session(&SessionInit::new(U1, Harness::Claude, SessionKind::Cli), T)
            .unwrap();
        d.add_session(&sub(U2, U1), T).unwrap();
        d.add_session(&sub(U3, U2), T).unwrap();
        d.map.insert("primarySessionId".into(), json!(U1));
        assert!(
            d.delete_session_tree("nope", "2026-03-03T00:00:00.000Z")
                .is_empty()
        );
        assert_eq!(d.map["updatedAt"], T, "없는 세션은 아무것도 바꾸지 않는다");
        let gone = d.delete_session_tree(U1, "2026-03-03T00:00:00.000Z");
        assert_eq!(gone.len(), 3);
        assert!(d.sessions().is_empty());
        assert_eq!(d.map["primarySessionId"], Value::Null);
    }

    // 잡는 결함: 고치기가 없는 세션을 조용히 넘기거나, 칸 지우기가 칸 순서를 흩는다.
    #[test]
    fn update_session_errors_when_missing_and_keeps_key_order() {
        let mut d = doc();
        let mut init = SessionInit::new(U1, Harness::Claude, SessionKind::Cli);
        init.title = Some("t".into());
        d.add_session(&init, T).unwrap();
        let e = d
            .update_session(U2, &SessionPatch::default(), T)
            .unwrap_err();
        assert_eq!(e.kind, ErrorKind::NotFound);
        let p = SessionPatch {
            title: Some(None),
            closed_at: Some(Some("x".into())),
            last_chatted_at: Some("y".into()),
            ..Default::default()
        };
        d.update_session(U1, &p, T).unwrap();
        let keys: Vec<&String> = d.map["sessions"][0].as_object().unwrap().keys().collect();
        assert_eq!(
            keys,
            [
                "sessionId",
                "model",
                "modelSessionId",
                "createdAt",
                "closedAt",
                "kind",
                "lastChattedAt"
            ]
        );
    }

    // 잡는 결함: 공백 이름·빈 제목이 저장돼 목록에서 사라지거나 파일이 TS와 다른 모양으로 써진다.
    #[test]
    fn new_doc_shape_and_pretty_bytes() {
        let d = doc();
        let text = serde_json::to_string_pretty(&d.map).unwrap();
        assert!(text.starts_with("{\n  \"workspaceId\": \"p-1234\","));
        assert!(!text.ends_with('\n'));
        assert_eq!(d.title(), Some("p"));
    }

    // 잡는 결함: 읽기 전용으로 읽는 함수가 옛 형식 파일을 디스크에서 바꾼다.
    #[test]
    fn read_does_not_write_and_repairs_legacy_in_memory() {
        let home = tempfile::tempdir().unwrap();
        let paths = Paths::new(&crate::paths::HomeEnv::isolated(home.path()), false);
        let dir = paths.workspace_dir("legacy-1");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("workspace.json"), "{}").unwrap();
        std::fs::write(
            dir.join("sessions.json"),
            format!(r#"[{{"sessionId":"{U1}","model":"claude","name":"옛","active":true}}]"#),
        )
        .unwrap();
        let d = read_workspace(&paths, "legacy-1", T).unwrap();
        assert!(d.repaired);
        assert_eq!(d.sessions().len(), 1);
        assert_eq!(
            std::fs::read_to_string(dir.join("workspace.json")).unwrap(),
            "{}"
        );
        assert_eq!(
            read_workspace(&paths, "../x", T).unwrap_err().kind,
            ErrorKind::Invalid
        );
        assert_eq!(
            read_workspace(&paths, "none-1", T).unwrap_err().kind,
            ErrorKind::NotFound
        );
    }

    // 잡는 결함(검토 2-1): 옛 sessions.json을 못 읽거나 깨졌을 때 빈 세션 명부로 흡수를 확정해, 원본이 복구돼도 세션이 영영 안 돌아온다.
    #[test]
    fn unreadable_legacy_sessions_defers_absorption() {
        use std::os::unix::fs::PermissionsExt;
        let home = tempfile::tempdir().unwrap();
        let paths = Paths::new(&crate::paths::HomeEnv::isolated(home.path()), false);
        let dir = paths.workspace_dir("legacy-2");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("workspace.json"), "{}").unwrap();
        // (1) 파일이 없으면 빈 명부로 흡수한다.
        let d = read_workspace(&paths, "legacy-2", T).unwrap();
        assert!(d.repaired && d.sessions().is_empty());
        // (2) 깨진 JSON이면 미룬다(오류, 디스크는 그대로).
        std::fs::write(dir.join("sessions.json"), "{not json").unwrap();
        let e = read_workspace(&paths, "legacy-2", T).unwrap_err();
        assert_eq!(e.kind, ErrorKind::Failed);
        assert_eq!(
            std::fs::read_to_string(dir.join("workspace.json")).unwrap(),
            "{}"
        );
        // (3) 읽기 권한이 없어도 미룬다.
        let good = format!(r#"[{{"sessionId":"{U1}","model":"claude"}}]"#);
        std::fs::write(dir.join("sessions.json"), &good).unwrap();
        std::fs::set_permissions(
            dir.join("sessions.json"),
            std::fs::Permissions::from_mode(0o000),
        )
        .unwrap();
        assert!(read_workspace(&paths, "legacy-2", T).is_err());
        // (4) 복구되면 그때 흡수한다.
        std::fs::set_permissions(
            dir.join("sessions.json"),
            std::fs::Permissions::from_mode(0o644),
        )
        .unwrap();
        let d = read_workspace(&paths, "legacy-2", T).unwrap();
        assert_eq!(d.sessions().len(), 1);
    }

    // 잡는 결함(재검토 2-1 보조): 이동 뒤 옛 id로 대기하던 쓰기가 그 id의 `workspace.json`이 있는지 싸게 확인할 길이 없어 옛 자리를 다시 만든다.
    #[test]
    fn exists_reports_current_workspace_json_only() {
        let home = tempfile::tempdir().unwrap();
        let paths = Paths::new(&crate::paths::HomeEnv::isolated(home.path()), false);
        assert!(!exists(&paths, "w-1"));
        write_workspace(&paths, "w-1", &doc()).unwrap();
        assert!(exists(&paths, "w-1"));
        std::fs::rename(paths.workspace_dir("w-1"), paths.workspace_dir("w-2")).unwrap();
        assert!(!exists(&paths, "w-1") && exists(&paths, "w-2"));
        assert!(!exists(&paths, "../w-2") && !exists(&paths, ""));
        std::fs::create_dir_all(paths.workspace_dir("w-3").join("workspace.json")).unwrap();
        assert!(!exists(&paths, "w-3"), "폴더는 파일이 아니다");
    }
}
