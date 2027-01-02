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
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use crate::core::Core;
use crate::error::CoreError;
use crate::fsutil::now_iso;
use crate::git_remote;
use crate::paths::Paths;
use crate::protocol::{
    Empty, Event, MemoryDeleteParams, MemoryListResult, MemoryPathsResult, MemoryReadParams,
    MemorySetPinnedParams, methods,
};
use crate::registry::{Registry, WorkspaceRegistered};
use crate::types::{MemoryDoc, MemoryScope};

pub use store::{MemoryRecord, Side};
pub use write::{WriteCaller, WriteFields, WriteRequest};

/// 워크스페이스 폴더(`workspaces/<id>/`)의 `workspace.json`에 적힌 저장소 경로.
fn repo_of(workspace_dir: &Path) -> Option<PathBuf> {
    let map = crate::workspace_store::read_raw(&workspace_dir.join("workspace.json")).ok()?;
    map.get("workspacePath")
        .and_then(serde_json::Value::as_str)
        .filter(|p| !p.is_empty())
        .map(PathBuf::from)
}

/// 프로젝트 기억 폴더 자리가 바뀐 횟수: 다른 키 자리로 옮겼거나(경로 키 → origin 키 이전, 이어받기의 경로 키 이동) 키
/// 자리를 처음 만들었다. 바꾼 쪽이 기억 줄 안에서 올린다. 키를 기억 줄 밖에서 조회한 쪽은 줄 안에서 이 값이 조회 전과 같은지
/// 보고, 다르면 다시 조회한다(조회와 줄 사이에 다른 키의 자리가 생겼거나 옮겨졌으면 낡은 키로 쓰지 않는다).
/// 프로세스 하나에 core가 하나라 전역으로 둔다(시험에서 core 여럿이 같이 돌면 한 번 더 조회할 뿐이다).
static PROJECT_DIRS_CHANGED: AtomicU64 = AtomicU64::new(0);

/// 기억 줄 안에서 프로젝트 기억 폴더를 다른 키 자리로 옮겼거나 키 자리를 처음 만들었다.
pub(crate) fn note_project_dir_changed() {
    PROJECT_DIRS_CHANGED.fetch_add(1, Ordering::SeqCst);
}

/// 줄 밖 조회를 몇 번까지 하는가. 그동안 위치·키 상태가 계속 바뀌면 마지막에는 줄 안에서 조회한다(반드시 끝난다).
const KEY_LOOKUP_TRIES: usize = 3;

/// 기억 줄 안에서 부른다. 조회한 키(`key`)로 저장소 `repo`의 프로젝트 자리를 정한다. 키가 origin 기준이면 경로 키 폴더 →
/// origin 키 이전을 먼저 시도하고(읽기 전용이면 하지 않는다), 옮기지 못해 경로 키 폴더만 남아 있으면 경로 키를 쓴다.
/// 옮겼으면 끝나지 않은 이전 저널도 새 자리를 가리키게 한다. (자리, 옮겼는가).
fn settle_project_in_lane(
    paths: &Paths,
    readonly: bool,
    repo: &Path,
    key: git_remote::ProjectProfileKey,
) -> (Side, bool) {
    if key.keyed_by == git_remote::KeyedBy::Path {
        return (Side::project(key.id), false);
    }
    let path_side = Side::project(git_remote::profile_id_for_path(repo));
    let remote = Side::project(key.id);
    let adopted = !readonly
        && git_remote::adopt_path_keyed_project(&paths.projects_dir(), repo, &remote.profile_id);
    if adopted {
        note_project_dir_changed();
        if let Err(e) = migrate::retarget_journals(paths, &path_side, &remote) {
            tracing::warn!("memory: 이전 저널의 프로젝트 자리를 고치지 못했다: {e}");
        }
    }
    if path_side.dir(paths).exists() && !remote.dir(paths).exists() {
        (path_side, adopted)
    } else {
        (remote, adopted)
    }
}

/// 프로젝트 자리를 정하고 같은 기억 줄 안에서 `f`를 한다. 저장소 경로는 `repo_of_now`가 준다(없으면 프로젝트 자리 없음).
///
/// 키 조회(git config, 최대 3초)는 기억 줄 밖에서 한다. 줄 안에서는 조회에 쓴 저장소 경로(`repo_of_now`를 다시 부른 값)와
/// 키 상태(`PROJECT_DIRS_CHANGED`)가 그대로인지 보고, 바뀌었으면 줄을 놓고 다시 조회한다. 그대로면 이전·`f`를 같은 줄 안에서 하므로
/// 그사이 다른 작업이 프로필을 옮기지 못한다. 옮겼으면 `memory.changed`.
async fn with_project<T, F, Fut>(
    core: &Core,
    repo_of_now: impl Fn() -> Option<PathBuf>,
    f: F,
) -> Result<T, CoreError>
where
    F: FnOnce(Paths, Option<Side>) -> Fut,
    Fut: std::future::Future<Output = T>,
{
    let paths = core.paths().clone();
    let readonly = core.readonly_reason().is_some();
    let lane = core.queues().memory();
    let mut f = Some(f);
    for attempt in 1..=KEY_LOOKUP_TRIES {
        let in_lane_lookup = attempt == KEY_LOOKUP_TRIES;
        let repo = repo_of_now();
        let changes = PROJECT_DIRS_CHANGED.load(Ordering::SeqCst);
        let key = match &repo {
            Some(r) if !in_lane_lookup => Some(git_remote::resolve_project_profile_key(r).await),
            _ => None,
        };
        let done = lane
            .run(|| async {
                let (repo, key) = if in_lane_lookup {
                    let repo = repo_of_now();
                    let key = match &repo {
                        Some(r) => Some(git_remote::resolve_project_profile_key(r).await),
                        None => None,
                    };
                    (repo, key)
                } else {
                    if repo_of_now() != repo
                        || PROJECT_DIRS_CHANGED.load(Ordering::SeqCst) != changes
                    {
                        return None;
                    }
                    (repo, key)
                };
                let (project, adopted) = match (repo, key) {
                    (Some(r), Some(k)) => {
                        let (side, adopted) = settle_project_in_lane(&paths, readonly, &r, k);
                        (Some(side), adopted)
                    }
                    _ => (None, false),
                };
                // 이 작업이 키 자리를 처음 만들면(첫 기억 쓰기 등) 줄 밖에서 조회 중인 다른 작업이 다시 조회하게 한다.
                let created_from = project
                    .as_ref()
                    .filter(|s| !s.dir(&paths).exists())
                    .cloned();
                let f = f.take().expect("f는 자리를 정한 한 번만 부른다");
                let out = f(paths.clone(), project).await;
                if created_from.is_some_and(|s| s.dir(&paths).exists()) {
                    note_project_dir_changed();
                }
                Some((out, adopted))
            })
            .await?;
        if let Some((out, adopted)) = done {
            if adopted {
                core.emit_all(Event::MemoryChanged);
            }
            return Ok(out);
        }
    }
    unreachable!("마지막 시도는 줄 안에서 조회해 늘 끝난다")
}

/// 기억 줄을 잡고, 그 안에서 이 워크스페이스의 프로젝트 자리를 정한 뒤(정하지 못하면 `None`) 같은 줄 안에서 `f`를 한다
/// ([`with_project`]: 키 조회는 줄 밖, 위치·키 상태 재확인과 이전·`f`는 줄 안).
async fn in_lane<T, F, Fut>(core: &Core, workspace_dir: &Path, f: F) -> Result<T, CoreError>
where
    F: FnOnce(Paths, Option<Side>) -> Fut,
    Fut: std::future::Future<Output = T>,
{
    with_project(core, || repo_of(workspace_dir), f).await
}

fn sides_with(project: Option<Side>) -> Vec<Side> {
    std::iter::once(Side::global()).chain(project).collect()
}

/// 이 워크스페이스의 프로젝트 키(기억 줄 안에서 정한다, 필요하면 이전 포함). 정하지 못하면 `None`.
/// 돌려준 뒤에는 키가 바뀔 수 있으니 기억 파일을 쓰는 쪽은 이 모듈의 함수를 쓴다. 기억 줄을 쥔 채 부르지 않는다.
pub async fn project_key_for_workspace_dir(core: &Core, workspace_dir: &Path) -> Option<String> {
    in_lane(core, workspace_dir, |_, p| async move {
        p.map(|s| s.profile_id)
    })
    .await
    .ok()
    .flatten()
}

/// 이 워크스페이스에서 기억이 설 수 있는 자리: 전역, 그리고 프로젝트 자리를 정할 수 있으면 프로젝트. 기억 줄을 쥔 채 부르지 않는다.
pub async fn sides_for_workspace_dir(core: &Core, workspace_dir: &Path) -> Vec<Side> {
    in_lane(core, workspace_dir, |_, p| async move { sides_with(p) })
        .await
        .unwrap_or_else(|_| vec![Side::global()])
}

fn workspace_dir_of(core: &Core, workspace_id: &str) -> Result<PathBuf, CoreError> {
    if !crate::workspace_id::is_safe_segment(workspace_id) {
        return Err(CoreError::invalid(format!(
            "워크스페이스 id가 틀렸다: {workspace_id:?}"
        )));
    }
    Ok(core.paths().workspace_dir(workspace_id))
}

fn no_project() -> CoreError {
    CoreError::not_found(write::NO_PROJECT_SIDE)
}

/// 기억 줄 안에서 한 자리를 정하고 `f`를 한다. 전역은 워크스페이스가 필요 없다.
async fn with_side<T, F>(
    core: &Core,
    scope: MemoryScope,
    workspace_id: Option<&str>,
    f: F,
) -> Result<T, CoreError>
where
    F: FnOnce(&Paths, &Side) -> Result<T, CoreError>,
{
    match scope {
        MemoryScope::Global => {
            let paths = core.paths().clone();
            core.queues()
                .memory()
                .run(|| async move { f(&paths, &Side::global()) })
                .await?
        }
        MemoryScope::Project => {
            let id = workspace_id
                .ok_or_else(|| CoreError::invalid("project 기억에는 workspaceId가 온다"))?;
            let dir = workspace_dir_of(core, id)?;
            in_lane(core, &dir, |paths, p| async move {
                f(&paths, &p.ok_or_else(no_project)?)
            })
            .await?
        }
    }
}

/// 한 자리의 기억을 목차 순서(고정 먼저, 유형 순, 이름 코드 포인트 순)로.
fn ordered_entries(paths: &Paths, side: &Side) -> Vec<crate::types::MemoryEntry> {
    let mut recs = store::read_memories(paths, side);
    format::order_for_index(&mut recs);
    recs.iter().map(MemoryRecord::entry).collect()
}

/// `memory global|project`: 그 자리의 기억(이름 코드 포인트 순). 프로젝트 자리를 못 정하면 `None`.
pub async fn list_for_cli(
    core: &Core,
    workspace_dir: &Path,
    scope: MemoryScope,
) -> Option<Vec<MemoryRecord>> {
    in_lane(core, workspace_dir, |paths, p| async move {
        let side = match scope {
            MemoryScope::Global => Side::global(),
            MemoryScope::Project => p?,
        };
        Some(store::read_memories(&paths, &side))
    })
    .await
    .ok()
    .flatten()
}

/// `memory read <name>`: 두 자리를 통틀어 이름으로 찾고, 찾으면 `memory-reads.jsonl`에 `{id, scope, at}`을 남긴다.
pub async fn read_for_cli(
    core: &Core,
    workspace_dir: &Path,
    name: &str,
) -> Option<(MemoryScope, MemoryRecord)> {
    let readonly = core.readonly_reason().is_some();
    let name = crate::transcript::js::trim(name).to_owned();
    in_lane(core, workspace_dir, |paths, p| async move {
        let (side, rec) = store::find(&paths, &sides_with(p), &name)?;
        if !readonly {
            store::append_read_log(&paths, rec.name(), side.scope, &now_iso());
        }
        Some((side.scope, rec))
    })
    .await
    .ok()
    .flatten()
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
    in_lane(core, workspace_dir, |paths, p| async move {
        let mut out = LaunchIndexes::default();
        for side in sides_with(p) {
            let path = store::sync_index(&paths, &side).unwrap_or_else(|e| {
                tracing::warn!("memory: 목차를 다시 만들지 못했다: {e}");
                None
            });
            match side.scope {
                MemoryScope::Global => out.global = path,
                MemoryScope::Project => out.project = path,
            }
        }
        out
    })
    .await
    .unwrap_or_default()
}

/// 워크스페이스 첫 등록: 경로 키 프로젝트 폴더를 origin 키로 옮기고(있으면) 그 자리의 `workspaces.json`에 경로를 적는다
/// (옮기지 못했으면 경로 키 자리). 워크스페이스 줄 안에서 불리고 기억 줄을 잡는다. 실패하면 다음 등록 때 다시 불린다.
pub async fn on_workspace_registered(core: Core, w: WorkspaceRegistered) -> Result<(), CoreError> {
    let path = w.workspace_path.clone();
    with_project(
        &core,
        || Some(w.workspace_path.clone()),
        |paths, side| async move {
            let side = side.ok_or_else(|| CoreError::failed("프로젝트 자리를 정하지 못했다"))?;
            store::record_project_workspace(
                &paths,
                &side.profile_id,
                &ergane_platform::path::stored(&path),
            )?;
            Ok::<(), CoreError>(())
        },
    )
    .await?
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
        let dir = workspace_dir_of(&ctx.core, &p.workspace_id)?;
        in_lane(&ctx.core, &dir, |paths, project| async move {
            let project = project.ok_or_else(no_project)?;
            Ok(MemoryListResult {
                global: ordered_entries(&paths, &Side::global()),
                project: ordered_entries(&paths, &project),
                project_key: project.profile_id,
            })
        })
        .await?
    });

    r.handle::<methods::MemoryRead, _, _>(|ctx, p: MemoryReadParams| async move {
        let name = p.name.clone();
        with_side(
            &ctx.core,
            p.scope,
            p.workspace_id.as_deref(),
            |paths, side| {
                let (_, rec) =
                    store::find(paths, std::slice::from_ref(side), &name).ok_or_else(|| {
                        CoreError::not_found(format!("\"{name}\"에 해당하는 기억이 없다"))
                            .with_text("memory.not-found", [("name", name.to_string())])
                    })?;
                Ok(MemoryDoc {
                    entry: rec.entry(),
                    scope: side.scope,
                    body: rec.fields.body,
                })
            },
        )
        .await
    });

    r.handle::<methods::MemorySetPinned, _, _>(|ctx, p: MemorySetPinnedParams| async move {
        let changed = with_side(
            &ctx.core,
            p.scope,
            p.workspace_id.as_deref(),
            |paths, side| store::set_pinned(paths, side, &p.name, p.pinned),
        )
        .await?;
        if changed {
            ctx.core.emit_all(Event::MemoryChanged);
        }
        Ok(Empty {})
    });

    r.handle::<methods::MemoryDelete, _, _>(|ctx, p: MemoryDeleteParams| async move {
        with_side(
            &ctx.core,
            p.scope,
            p.workspace_id.as_deref(),
            |paths, side| store::delete(paths, std::slice::from_ref(side), &p.name),
        )
        .await?;
        ctx.core.emit_all(Event::MemoryChanged);
        Ok(Empty {})
    });

    r.handle::<methods::MemoryPaths, _, _>(|ctx, p| async move {
        let dir = workspace_dir_of(&ctx.core, &p.workspace_id)?;
        in_lane(&ctx.core, &dir, |paths, project| async move {
            let project = project.ok_or_else(no_project)?;
            Ok(MemoryPathsResult {
                global: ergane_platform::path::stored(&Side::global().docs_dir(&paths)),
                project: ergane_platform::path::stored(&project.docs_dir(&paths)),
            })
        })
        .await?
    });
}
