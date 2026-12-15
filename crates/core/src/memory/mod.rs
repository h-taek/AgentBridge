//! 기억 파일 읽기·추가·수정·삭제·고정, 목차 재생성, `workspaces.json`, 읽기 기록, 기억 폴더 감시, `memory.*`(spec/03 3.6절).
//!
//! 형식은 spec/02 3.4절이고 지금 TS(`globalStore.ts`·`globalMarkdown.ts`·`memoryMigrate.ts`)와 바이트가 같다(golden).
//! 기억 파일 쓰기는 모두 기억 줄(`Queues::memory`) 안에서 한다.
//!
//! 다른 작업이 쓰는 공개 함수:
//! - CLI 명령(B4-2): [`write::write`](`memory add`·`update`·`delete`), [`list_for_cli`](`memory global|project`),
//!   [`read_for_cli`](`memory read`, 읽기 기록 포함).
//! - 세션 띄우기(B3-2 `adapter`): [`sync_indexes_for_launch`] — 목차를 다시 만들고 지시문에 넣을 목차 경로를 준다.
//! - 프로젝트 자리: [`sides_for_workspace_dir`], [`project_key_for_workspace_dir`].

pub mod format;
pub mod migrate;
pub mod store;
pub mod validate;
pub mod watch;
pub mod write;

#[cfg(test)]
mod golden_tests;
#[cfg(test)]
mod tests;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use crate::core::Core;
use crate::error::CoreError;
use crate::fsutil::now_iso;
use crate::git_remote;
use crate::protocol::{
    Empty, Event, MemoryListResult, MemoryPathsResult, MemoryReadParams, MemorySetPinnedParams,
    methods,
};
use crate::registry::{Registry, WorkspaceRegistered};
use crate::types::{MemoryDoc, MemoryScope};

pub use store::{MemoryRecord, Side};
pub use write::{WriteCaller, WriteFields, WriteRequest};

/// 워크스페이스 폴더(`workspaces/<id>/`)의 `workspace.json`에 적힌 저장소 경로로 프로젝트 키를 정한다.
/// 기록이 없거나 경로가 없으면 `None`(프로젝트 자리를 못 정한다).
///
/// 키가 origin 기준이면 경로 키 폴더 → origin 키 이전을 기억 줄 안에서 먼저 시도한다(core가 떠 있는 동안 origin이 새로
/// 생겨도 기존 기억을 이어받은 뒤 새 키를 쓴다). 기억 줄을 쥔 채 부르지 않는다.
pub async fn project_key_for_workspace_dir(core: &Core, workspace_dir: &Path) -> Option<String> {
    let map = crate::workspace_store::read_raw(&workspace_dir.join("workspace.json")).ok()?;
    let path = map
        .get("workspacePath")
        .and_then(serde_json::Value::as_str)
        .filter(|p| !p.is_empty())?;
    let key = git_remote::resolve_project_profile_key(Path::new(path)).await;
    if key.keyed_by == git_remote::KeyedBy::Remote && core.readonly_reason().is_none() {
        adopt_in_lane(core, Path::new(path), &key.id).await;
    }
    Some(key.id)
}

/// 경로 키 프로젝트 폴더를 `key` 자리로 옮긴다(기억 줄 안). 옮겼으면 `memory.changed`.
async fn adopt_in_lane(core: &Core, cwd: &Path, key: &str) {
    let projects = core.paths().projects_dir();
    let (cwd, key) = (cwd.to_path_buf(), key.to_owned());
    match core
        .queues()
        .memory()
        .run(|| async move { git_remote::adopt_path_keyed_project(&projects, &cwd, &key) })
        .await
    {
        Ok(true) => core.emit_all(Event::MemoryChanged),
        Ok(false) => {}
        Err(e) => tracing::warn!("memory: 프로젝트 기억 이전을 시도하지 못했다: {e}"),
    }
}

/// 이 워크스페이스에서 기억이 설 수 있는 자리: 전역, 그리고 프로젝트 자리를 정할 수 있으면 프로젝트.
pub async fn sides_for_workspace_dir(core: &Core, workspace_dir: &Path) -> Vec<Side> {
    let mut sides = vec![Side::global()];
    if let Some(key) = project_key_for_workspace_dir(core, workspace_dir).await {
        sides.push(Side::project(key));
    }
    sides
}

fn workspace_dir_of(core: &Core, workspace_id: &str) -> Result<PathBuf, CoreError> {
    if !crate::workspace_id::is_safe_segment(workspace_id) {
        return Err(CoreError::invalid(format!(
            "워크스페이스 id가 틀렸다: {workspace_id:?}"
        )));
    }
    Ok(core.paths().workspace_dir(workspace_id))
}

async fn project_side(core: &Core, workspace_id: &str) -> Result<Side, CoreError> {
    let dir = workspace_dir_of(core, workspace_id)?;
    project_key_for_workspace_dir(core, &dir)
        .await
        .map(Side::project)
        .ok_or_else(|| CoreError::not_found(write::NO_PROJECT_SIDE))
}

async fn side_for(
    core: &Core,
    scope: MemoryScope,
    workspace_id: Option<&str>,
) -> Result<Side, CoreError> {
    match scope {
        MemoryScope::Global => Ok(Side::global()),
        MemoryScope::Project => {
            let id = workspace_id
                .ok_or_else(|| CoreError::invalid("project 기억에는 workspaceId가 온다"))?;
            project_side(core, id).await
        }
    }
}

/// 한 자리의 기억을 목차 순서(고정 먼저, 유형 순, 이름 코드 포인트 순)로.
fn ordered_entries(core: &Core, side: &Side) -> Vec<crate::types::MemoryEntry> {
    let mut recs = store::read_memories(core.paths(), side);
    format::order_for_index(&mut recs);
    recs.iter().map(MemoryRecord::entry).collect()
}

/// `memory global|project`: 그 자리의 기억(이름 코드 포인트 순). 프로젝트 자리를 못 정하면 `None`.
pub async fn list_for_cli(
    core: &Core,
    workspace_dir: &Path,
    scope: MemoryScope,
) -> Option<Vec<MemoryRecord>> {
    let side = match scope {
        MemoryScope::Global => Side::global(),
        MemoryScope::Project => {
            Side::project(project_key_for_workspace_dir(core, workspace_dir).await?)
        }
    };
    Some(store::read_memories(core.paths(), &side))
}

/// `memory read <name>`: 두 자리를 통틀어 이름으로 찾고, 찾으면 `memory-reads.jsonl`에 `{id, scope, at}`을 남긴다.
pub async fn read_for_cli(
    core: &Core,
    workspace_dir: &Path,
    name: &str,
) -> Option<(MemoryScope, MemoryRecord)> {
    let sides = sides_for_workspace_dir(core, workspace_dir).await;
    let (side, rec) = store::find(core.paths(), &sides, crate::transcript::js::trim(name))?;
    if core.readonly_reason().is_none() {
        store::append_read_log(core.paths(), rec.name(), side.scope, &now_iso());
    }
    Some((side.scope, rec))
}

/// 세션을 띄울 때 지시문에 넣을 목차 경로. 자리 폴더가 없으면 `None`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LaunchIndexes {
    pub global: Option<PathBuf>,
    pub project: Option<PathBuf>,
}

/// 세션을 띄우기 전에 두 자리의 목차를 기억 파일에서 다시 만든다(spec/02 3.4절). 기억 줄을 잡는다
/// (세션·워크스페이스 줄을 쥔 채 불러도 된다). 실패한 자리는 `None`이다.
pub async fn sync_indexes_for_launch(core: &Core, workspace_dir: &Path) -> LaunchIndexes {
    let sides = sides_for_workspace_dir(core, workspace_dir).await;
    let paths = core.paths().clone();
    core.queues()
        .memory()
        .run(|| async move {
            let mut out = LaunchIndexes::default();
            for side in &sides {
                let p = store::sync_index(&paths, side).unwrap_or_else(|e| {
                    tracing::warn!("memory: 목차를 다시 만들지 못했다: {e}");
                    None
                });
                match side.scope {
                    MemoryScope::Global => out.global = p,
                    MemoryScope::Project => out.project = p,
                }
            }
            out
        })
        .await
        .unwrap_or_default()
}

/// 워크스페이스 첫 등록: 경로 키 프로젝트 폴더를 origin 키로 옮기고(있으면) `workspaces.json`에 경로를 적는다.
/// 워크스페이스 줄 안에서 불리고 기억 줄을 잡는다. 실패하면 다음 등록 때 다시 불린다.
pub async fn on_workspace_registered(core: Core, w: WorkspaceRegistered) -> Result<(), CoreError> {
    let key = git_remote::resolve_project_profile_key(&w.workspace_path).await;
    let paths = core.paths().clone();
    let path = w.workspace_path.clone();
    let adopted = core
        .queues()
        .memory()
        .run(|| async move {
            let adopted =
                git_remote::adopt_path_keyed_project(&paths.projects_dir(), &path, &key.id);
            store::record_project_workspace(&paths, &key.id, &path.to_string_lossy())?;
            Ok::<bool, CoreError>(adopted)
        })
        .await??;
    if adopted {
        core.emit_all(Event::MemoryChanged);
    }
    Ok(())
}

/// core가 뜰 때: 옛 형식 기억 이전. 실패해도 core는 뜬다(기억이 옛 형식으로 남을 뿐이다).
async fn migrate_on_startup(core: &Core) {
    let paths = core.paths().clone();
    let r = core
        .queues()
        .memory()
        .run(|| async move {
            migrate::migrate_legacy(&paths, &migrate::local_stamp(std::time::SystemTime::now()))
        })
        .await;
    match r {
        Ok(Ok(m)) if m.migrated > 0 => tracing::info!(
            "memory: {}건을 새 형식으로 옮겼다 (백업 {})",
            m.migrated,
            m.backup_dir
                .map(|p| p.display().to_string())
                .unwrap_or_default()
        ),
        Ok(Ok(_)) => {}
        Ok(Err(e)) => tracing::warn!("memory: 마이그레이션 실패 — {e}"),
        Err(e) => tracing::warn!("memory: 마이그레이션 실패 — {e}"),
    }
}

pub fn register(r: &mut Registry) {
    let watcher: Arc<Mutex<Option<notify::RecommendedWatcher>>> = Arc::default();

    let slot = watcher.clone();
    r.on_startup(move |core: Core| {
        let slot = slot.clone();
        async move {
            if core.readonly_reason().is_none() {
                migrate_on_startup(&core).await;
            }
            let weak = core.downgrade();
            match watch::spawn_watch(&core.paths().global_dir(), move || {
                if let Some(c) = weak.upgrade() {
                    c.emit_all(Event::MemoryChanged);
                }
            }) {
                Ok(w) => *slot.lock().expect("memory watcher") = Some(w),
                Err(e) => tracing::warn!("{e}"),
            }
            Ok::<(), CoreError>(())
        }
    });
    let slot = watcher;
    r.on_shutdown(move |_core, _reason| {
        let slot = slot.clone();
        async move {
            slot.lock().expect("memory watcher").take();
        }
    });

    r.on_workspace_registered(on_workspace_registered);

    r.handle::<methods::MemoryList, _, _>(|ctx, p| async move {
        let project = project_side(&ctx.core, &p.workspace_id).await?;
        Ok(MemoryListResult {
            global: ordered_entries(&ctx.core, &Side::global()),
            project: ordered_entries(&ctx.core, &project),
            project_key: project.profile_id,
        })
    });

    r.handle::<methods::MemoryRead, _, _>(|ctx, p: MemoryReadParams| async move {
        let side = side_for(&ctx.core, p.scope, p.workspace_id.as_deref()).await?;
        let (_, rec) = store::find(ctx.core.paths(), std::slice::from_ref(&side), &p.name)
            .ok_or_else(|| {
                CoreError::not_found(format!("\"{}\"에 해당하는 기억이 없다", p.name))
            })?;
        Ok(MemoryDoc {
            entry: rec.entry(),
            scope: side.scope,
            body: rec.fields.body,
        })
    });

    r.handle::<methods::MemorySetPinned, _, _>(|ctx, p: MemorySetPinnedParams| async move {
        let side = side_for(&ctx.core, p.scope, p.workspace_id.as_deref()).await?;
        let paths = ctx.core.paths().clone();
        let changed = ctx
            .core
            .queues()
            .memory()
            .run(|| async move { store::set_pinned(&paths, &side, &p.name, p.pinned) })
            .await??;
        if changed {
            ctx.core.emit_all(Event::MemoryChanged);
        }
        Ok(Empty {})
    });

    r.handle::<methods::MemoryPaths, _, _>(|ctx, p| async move {
        let project = project_side(&ctx.core, &p.workspace_id).await?;
        let paths = ctx.core.paths();
        Ok(MemoryPathsResult {
            global: Side::global()
                .docs_dir(paths)
                .to_string_lossy()
                .into_owned(),
            project: project.docs_dir(paths).to_string_lossy().into_owned(),
        })
    });
}
