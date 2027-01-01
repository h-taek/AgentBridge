//! 폴더 이름 변경·이동 뒤 옛 워크스페이스 기록을 새 id로 이어받기(spec/03 3.3절, spec/02 2.6절).
//!
//! 새 id의 워크스페이스 줄 안에서 부른다(`workspace_store::register_folder`). 4단계는 `workspace.json`을 직접 덮어쓴다 —
//! 옛 id가 적힌 파일을 일반 읽기·쓰기로 고치면 옛 폴더가 다시 생긴다.

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{Value, json};

use crate::core::Core;
use crate::fsutil::now_iso;
use crate::git_remote::{self, KeyedBy, ProjectProfileKey};
use crate::memory::store::Side;
use crate::paths::Paths;
use crate::registry::{BoxFuture, Registry};
use crate::types::FolderMark;
use crate::workspace_id::{canonical_workspace_path, workspace_id};
use crate::workspace_store::{
    WorkspaceListEntry, list_workspaces, read_folder_mark, read_raw, write_raw,
};

pub fn register(_r: &mut Registry) {}

/// 이어받기 전체(후보 재검증부터 마지막 단계까지)를 한 번에 하나만 돌린다. 쓰기 줄 밖에서 잡고, 줄은 그 안에서 차례로 잡는다.
static TAKEOVER_SERIAL: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

const GIT_WRITE_TIMEOUT: Duration = Duration::from_secs(120);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TakeoverResult {
    /// 할 일 없음.
    None,
    TookOver {
        from_id: String,
        to_id: String,
    },
    /// 끊긴 이어받기를 마저 했다.
    Resumed {
        to_id: String,
    },
    Ambiguous {
        candidates: Vec<String>,
    },
    Failed {
        step: &'static str,
        error: String,
    },
}

/// 바깥(git 명령·표지 읽기)과 닿는 자리. 시험은 가짜로 바꾼다.
pub trait TakeoverDeps: Send + Sync {
    /// `ws`의 워크스페이스 쓰기 줄 안에서 `job`을 돌린다. 기본은 줄 없이 바로 돌린다(줄이 없는 시험용).
    /// 이어받기는 줄을 하나씩만 잡는다: 옛 id 줄 → (놓고) → 새 id 줄. 같은 종류 줄 둘을 겹쳐 쥐지 않는다.
    fn in_workspace_lane<'a>(
        &'a self,
        _ws: &'a str,
        job: BoxFuture<'a, TakeoverResult>,
    ) -> BoxFuture<'a, TakeoverResult> {
        job
    }
    /// 기억 쓰기 줄 안에서 `job`을 돌린다(새 id 워크스페이스 줄을 쥔 채 부른다: 워크스페이스 → 기억 순서). 기본은 줄 없이 바로.
    fn in_memory_lane<'a>(
        &'a self,
        job: BoxFuture<'a, Result<(), String>>,
    ) -> BoxFuture<'a, Result<(), String>> {
        job
    }
    /// `workspace.json`의 `updatedAt`에 쓸 지금 시각(시험은 고정한다).
    fn now(&self) -> String {
        now_iso()
    }
    fn read_folder_mark(&self, folder: &Path) -> Option<FolderMark>;
    /// `git worktree repair <trees...>`(저장소 폴더에서). 실패하면 `Err`.
    fn repair_worktrees(
        &self,
        repo: &Path,
        trees: Vec<PathBuf>,
    ) -> BoxFuture<'_, Result<(), String>>;
    fn resolve_project_profile(&self, cwd: &Path) -> BoxFuture<'_, ProjectProfileKey>;
}

/// 실제 git·파일 시스템과 `Core`의 쓰기 줄을 쓰는 구현. `core`가 없으면(시험) 줄 없이 돈다.
pub struct SystemDeps {
    core: Option<Core>,
}

impl SystemDeps {
    pub fn new(core: Core) -> SystemDeps {
        SystemDeps { core: Some(core) }
    }
    /// 쓰기 줄 없이(단독 시험).
    pub fn without_lanes() -> SystemDeps {
        SystemDeps { core: None }
    }
}

impl TakeoverDeps for SystemDeps {
    fn in_workspace_lane<'a>(
        &'a self,
        ws: &'a str,
        job: BoxFuture<'a, TakeoverResult>,
    ) -> BoxFuture<'a, TakeoverResult> {
        let Some(core) = &self.core else { return job };
        let lane = core.queues().workspace(ws);
        Box::pin(async move {
            match lane.run(move || job).await {
                Ok(r) => r,
                Err(e) => failed("lane", e.message),
            }
        })
    }

    fn in_memory_lane<'a>(
        &'a self,
        job: BoxFuture<'a, Result<(), String>>,
    ) -> BoxFuture<'a, Result<(), String>> {
        let Some(core) = &self.core else { return job };
        let lane = core.queues().memory();
        Box::pin(async move {
            match lane.run(move || job).await {
                Ok(r) => r,
                Err(e) => Err(e.message),
            }
        })
    }

    fn read_folder_mark(&self, folder: &Path) -> Option<FolderMark> {
        read_folder_mark(folder)
    }

    fn repair_worktrees(
        &self,
        repo: &Path,
        trees: Vec<PathBuf>,
    ) -> BoxFuture<'_, Result<(), String>> {
        let repo = repo.to_path_buf();
        Box::pin(async move {
            let mut cmd = tokio::process::Command::new("git");
            cmd.args(["worktree", "repair"])
                .args(&trees)
                .current_dir(&repo)
                .stdin(std::process::Stdio::null())
                .kill_on_drop(true);
            let out = tokio::time::timeout(GIT_WRITE_TIMEOUT, cmd.output())
                .await
                .map_err(|_| "git worktree repair가 시간 안에 끝나지 않았다".to_owned())?
                .map_err(|e| e.to_string())?;
            if out.status.success() {
                Ok(())
            } else {
                Err(String::from_utf8_lossy(&out.stderr).trim().to_owned())
            }
        })
    }

    fn resolve_project_profile(&self, cwd: &Path) -> BoxFuture<'_, ProjectProfileKey> {
        let cwd = cwd.to_path_buf();
        Box::pin(async move { git_remote::resolve_project_profile_key(&cwd).await })
    }
}

fn is_same_path(recorded: Option<&str>, folder: &str) -> bool {
    match recorded {
        Some(r) if !r.is_empty() => canonical_workspace_path(Path::new(r)) == folder,
        _ => false,
    }
}

fn same_mark(a: &Option<FolderMark>, b: &FolderMark) -> bool {
    a.as_ref() == Some(b)
}

/// 옛 경로는 이미 옮겨져 마지막 조각이 없으므로, 남아 있는 상위 폴더까지 실경로를 풀어 옮기기 전
/// `canonical_workspace_path`(예: macOS `/var` → `/private/var`)와 맞춘다.
fn canonicalize_moved_path(p: &Path) -> PathBuf {
    use unicode_normalization::UnicodeNormalization;
    let mut tail: Vec<std::ffi::OsString> = vec![];
    let mut cur = ergane_platform::path::normal(p);
    loop {
        if let Ok(real) = std::fs::canonicalize(&cur) {
            let mut out = real;
            for t in tail.iter().rev() {
                out.push(t);
            }
            return PathBuf::from(out.to_string_lossy().nfc().collect::<String>());
        }
        match (
            cur.parent().map(Path::to_path_buf),
            cur.file_name().map(|n| n.to_owned()),
        ) {
            (Some(parent), Some(name)) => {
                tail.push(name);
                cur = parent;
            }
            _ => {
                return PathBuf::from(
                    ergane_platform::path::normal(p)
                        .to_string_lossy()
                        .nfc()
                        .collect::<String>(),
                );
            }
        }
    }
}

fn base_of(p: &str) -> String {
    p.trim_end_matches('/')
        .rsplit('/')
        .next()
        .unwrap_or("")
        .to_owned()
}

fn list_tree_dirs(trees: &Path) -> std::io::Result<Vec<PathBuf>> {
    let rd = match std::fs::read_dir(trees) {
        Ok(r) => r,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(vec![]),
        Err(e) => return Err(e),
    };
    let mut out = vec![];
    for e in rd {
        let e = e?;
        if e.file_type()?.is_dir() && !e.file_name().to_string_lossy().starts_with('.') {
            out.push(e.path());
        }
    }
    out.sort();
    Ok(out)
}

struct Finish<'a> {
    paths: &'a Paths,
    folder: &'a Path,
    folder_str: &'a str,
    new_id: &'a str,
    mark: &'a FolderMark,
    old_id: String,
    old_path: String,
    resumed: bool,
    deps: &'a dyn TakeoverDeps,
}

async fn finish(f: Finish<'_>) -> TakeoverResult {
    let new_dir = f.paths.workspace_dir(f.new_id);

    // 새 id 줄 안에서 지금 상태를 다시 본다: 이미 이 폴더로 끝났거나(되풀이 금지) 다른 폴더의 기록이면 아무것도 하지 않는다.
    match read_raw(&new_dir.join("workspace.json")) {
        Ok(m) => {
            if is_same_path(m.get("workspacePath").and_then(Value::as_str), f.folder_str) {
                return TakeoverResult::None;
            }
            let mk: Option<FolderMark> = m
                .get("folderMark")
                .and_then(|v| serde_json::from_value(v.clone()).ok());
            if !same_mark(&mk, f.mark) {
                return TakeoverResult::None;
            }
        }
        Err(_) => return TakeoverResult::None,
    }

    // 2단계: trees/ 아래 worktree 연결을 새 경로로 잇는다.
    let trees = match list_tree_dirs(&f.paths.trees_dir(f.new_id)) {
        Ok(t) => t,
        Err(e) => return failed("repair-worktrees", e.to_string()),
    };
    if !trees.is_empty()
        && let Err(error) = f.deps.repair_worktrees(f.folder, trees).await
    {
        return failed("repair-worktrees", error);
    }

    // 3단계: 프로젝트 기억이 경로 키일 때만 옛 경로 키 폴더를 새 경로 키로 옮긴다.
    let profile = f.deps.resolve_project_profile(f.folder).await;
    if profile.keyed_by == KeyedBy::Path && !f.old_path.is_empty() {
        let old_key =
            git_remote::profile_id_for_path(&canonicalize_moved_path(Path::new(&f.old_path)));
        let new_key = profile.id;
        if old_key != new_key {
            let from = f.paths.project_dir(&old_key);
            let to = f.paths.project_dir(&new_key);
            let moved = f
                .deps
                .in_memory_lane(Box::pin(async move {
                    if !from.exists() {
                        return Ok(());
                    }
                    if to.exists() {
                        tracing::info!(
                            "workspaceTakeover: 새 프로젝트 기억 자리({new_key})가 이미 있어 {old_key}를 옮기지 않았다"
                        );
                        return Ok(());
                    }
                    std::fs::rename(&from, &to).map_err(|e| e.to_string())?;
                    // 줄 밖에서 키를 조회한 기억 작업이 줄 안에서 다시 조회하게 한다.
                    crate::memory::note_project_dir_changed();
                    // 끝나지 않은 기억 이전 저널이 옛 키를 가리키면 새 자리로 돌린다(같은 기억 줄 안). 실패해도 이동은 끝났으니 이어간다.
                    if let Err(e) = crate::memory::migrate::retarget_journals(
                        f.paths,
                        &Side::project(old_key.clone()),
                        &Side::project(new_key.clone()),
                    ) {
                        tracing::warn!("workspaceTakeover: 기억 이전 저널을 새 키로 돌리지 못했다 — {e}");
                    }
                    Ok(())
                }))
                .await;
            if let Err(error) = moved {
                return failed("migrate-project-profile", error);
            }
        }
    }

    // 4단계: workspace.json을 직접 덮어쓴다.
    let meta_path = new_dir.join("workspace.json");
    let step4 = (|| -> Result<(), String> {
        let mut m = read_raw(&meta_path).map_err(|e| e.message)?;
        let title = {
            let b = base_of(f.folder_str);
            if b.is_empty() { f.new_id.to_owned() } else { b }
        };
        m.insert("workspaceId".into(), json!(f.new_id));
        m.insert("workspacePath".into(), json!(f.folder_str));
        m.insert("title".into(), json!(title));
        m.insert(
            "folderMark".into(),
            serde_json::to_value(f.mark).expect("mark"),
        );
        m.insert("updatedAt".into(), Value::String(f.deps.now()));
        write_raw(&meta_path, &m).map_err(|e| e.message)
    })();
    if let Err(error) = step4 {
        return failed("write-meta", error);
    }

    // 5단계: 옛 id → 새 id를 로그에 남긴다.
    tracing::info!("workspaceTakeover: {} → {}", f.old_id, f.new_id);
    if f.resumed {
        TakeoverResult::Resumed {
            to_id: f.new_id.to_owned(),
        }
    } else {
        TakeoverResult::TookOver {
            from_id: f.old_id,
            to_id: f.new_id.to_owned(),
        }
    }
}

fn failed(step: &'static str, error: String) -> TakeoverResult {
    tracing::warn!("workspaceTakeover: {step} 실패 — {error}");
    TakeoverResult::Failed { step, error }
}

/// 이어받기 판정. 디스크만 읽는다.
enum Plan {
    /// 이어받을 것이 없다: 정상 등록(기록 경로가 이 폴더), 이름이 같은 다른 프로젝트(표지가 다르거나 없음), 기록도 후보도
    /// 없는 새 폴더.
    Nothing,
    /// 새 id 자리에 같은 표지의 옛 경로 기록이 있다(끊긴 이어받기).
    Resume { old_id: String, old_path: String },
    /// 새 id 자리가 없고 표지가 같은 다른 경로의 기록(하나 이상)이 있다.
    Move(Vec<WorkspaceListEntry>),
}

/// 새 id 자리의 기록이 이 폴더의 경로·표지 그대로다(정상 재등록, 이어받을 것이 없다).
fn is_steady(paths: &Paths, folder_str: &str, new_id: &str, mark: &FolderMark) -> bool {
    read_raw(&paths.workspace_json(new_id)).is_ok_and(|m| {
        let mk: Option<FolderMark> = m
            .get("folderMark")
            .and_then(|v| serde_json::from_value(v.clone()).ok());
        is_same_path(m.get("workspacePath").and_then(Value::as_str), folder_str)
            && same_mark(&mk, mark)
    })
}

fn plan(paths: &Paths, folder_str: &str, new_id: &str, mark: &FolderMark) -> Plan {
    let new_meta = paths.workspace_json(new_id);
    if new_meta.exists() {
        // 정상 / 끊긴 이어받기 / 다른 프로젝트 충돌을 가른다.
        let Ok(existing) = read_raw(&new_meta) else {
            return Plan::Nothing;
        };
        let recorded = existing.get("workspacePath").and_then(Value::as_str);
        if is_same_path(recorded, folder_str) {
            return Plan::Nothing;
        }
        let existing_mark: Option<FolderMark> = existing
            .get("folderMark")
            .and_then(|v| serde_json::from_value(v.clone()).ok());
        if !same_mark(&existing_mark, mark) {
            // 표지가 다르거나 없으면 이름이 같은 다른 프로젝트다 — 뒤이은 등록이 충돌로 거절한다.
            return Plan::Nothing;
        }
        let old_id = existing
            .get("workspaceId")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or(new_id)
            .to_owned();
        return Plan::Resume {
            old_id,
            old_path: recorded.unwrap_or_default().to_owned(),
        };
    }
    // 새 id 자리가 없을 때: 표지가 같고 경로가 이 폴더가 아닌 후보.
    let candidates: Vec<_> = list_workspaces(paths)
        .into_iter()
        .filter(|e| {
            same_mark(&e.folder_mark, mark) && !is_same_path(Some(&e.workspace_path), folder_str)
        })
        .collect();
    if candidates.is_empty() {
        Plan::Nothing
    } else {
        Plan::Move(candidates)
    }
}

/// 새 폴더(`folder`, 정규화된 경로)로 열 때 옛 워크스페이스 기록을 이어받는다.
/// 새 id의 워크스페이스 줄 안에서 부른다.
///
/// 새 id 자리의 기록이 이 폴더의 경로·표지 그대로인 정상 재등록이면 전역 직렬화를 잡지 않고 바로 끝낸다 — 무관한 폴더의
/// 재등록이 다른 폴더의 이어받기를 기다리지 않는다. 그 밖(기록이 없는 새 폴더의 후보 찾기 포함)은 직렬화 안에서 판정한다:
/// 진행 중인 이어받기의 중간 상태를 보고 '후보 없음'을 확정하면 같은 폴더의 다음 이동이 빈 기록을 만든다.
pub async fn take_over_renamed_workspace(
    paths: &Paths,
    folder: &Path,
    deps: &dyn TakeoverDeps,
) -> TakeoverResult {
    let folder_str = folder.to_string_lossy().into_owned();
    let new_id = workspace_id(folder);
    let Some(mark) = deps.read_folder_mark(folder) else {
        return TakeoverResult::None;
    };
    if is_steady(paths, &folder_str, &new_id, &mark) {
        return TakeoverResult::None;
    }
    let _serial = TAKEOVER_SERIAL.lock().await;

    let candidates = match plan(paths, &folder_str, &new_id, &mark) {
        Plan::Nothing => return TakeoverResult::None,
        Plan::Resume { old_id, old_path } => {
            // 2~4단계는 새 id의 워크스페이스 줄 안에서(되풀이해도 같은 결과다).
            return deps
                .in_workspace_lane(
                    &new_id,
                    Box::pin(finish(Finish {
                        paths,
                        folder,
                        folder_str: &folder_str,
                        new_id: &new_id,
                        mark: &mark,
                        old_id,
                        old_path,
                        resumed: true,
                        deps,
                    })),
                )
                .await;
        }
        Plan::Move(candidates) => candidates,
    };
    if candidates.len() > 1 {
        let ids: Vec<String> = candidates.iter().map(|c| c.dir_id.clone()).collect();
        tracing::info!(
            "workspaceTakeover: 이어받을 후보가 둘 이상이라 건너뛴다 ({})",
            ids.join(", ")
        );
        return TakeoverResult::Ambiguous { candidates: ids };
    }
    let cand = &candidates[0];
    // 폴더 이름(물리 id)으로 옮긴다: 이어받기가 중간에 끊긴 폴더는 메타의 id와 폴더 이름이 다르다.
    let old_id = cand.dir_id.clone();

    // 1단계: 워크스페이스 폴더를 새 id 이름으로 옮긴다. 옛 id의 쓰기 줄 안에서 하므로, 그 id에 쓰던 작업이 끝난 뒤 옮겨지고
    // 줄에서 기다리던 쓰기는 옮긴 뒤에 돈다. 줄 안에서 후보가 아직 그대로인지 다시 확인한다(다른 이어받기가 먼저 옮겼을 수 있다).
    // 옛 줄을 놓은 뒤에 새 줄을 잡으므로 같은 종류 줄 둘을 겹쳐 쥐지 않는다(교착 없음).
    let old_dir = paths.workspace_dir(&old_id);
    let new_dir = paths.workspace_dir(&new_id);
    let step1 = deps
        .in_workspace_lane(
            &old_id,
            Box::pin(async {
                // 줄 안에서 후보가 그대로인지(폴더·표지·경로) 다시 본다.
                let still = read_raw(&old_dir.join("workspace.json")).is_ok_and(|m| {
                    let mk: Option<FolderMark> = m
                        .get("folderMark")
                        .and_then(|v| serde_json::from_value(v.clone()).ok());
                    same_mark(&mk, &mark)
                        && !is_same_path(
                            m.get("workspacePath").and_then(Value::as_str),
                            &folder_str,
                        )
                });
                if !still || new_dir.exists() {
                    return TakeoverResult::None;
                }
                match std::fs::rename(&old_dir, &new_dir) {
                    Ok(()) => TakeoverResult::TookOver {
                        from_id: old_id.clone(),
                        to_id: new_id.clone(),
                    },
                    Err(e) => failed("rename", e.to_string()),
                }
            }),
        )
        .await;
    if !matches!(step1, TakeoverResult::TookOver { .. }) {
        return step1;
    }
    deps.in_workspace_lane(
        &new_id,
        Box::pin(finish(Finish {
            paths,
            folder,
            folder_str: &folder_str,
            new_id: &new_id,
            mark: &mark,
            old_id: old_id.clone(),
            old_path: cand.workspace_path.clone(),
            resumed: false,
            deps,
        })),
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paths::HomeEnv;
    use crate::workspace_store::{new_doc, write_workspace};
    use std::sync::Mutex;

    struct Fake {
        fail_repair: bool,
        repaired: Mutex<Vec<Vec<PathBuf>>>,
    }

    impl TakeoverDeps for Fake {
        fn read_folder_mark(&self, f: &Path) -> Option<FolderMark> {
            read_folder_mark(f)
        }
        fn repair_worktrees(
            &self,
            _r: &Path,
            t: Vec<PathBuf>,
        ) -> BoxFuture<'_, Result<(), String>> {
            self.repaired.lock().unwrap().push(t);
            let fail = self.fail_repair;
            Box::pin(async move { if fail { Err("boom".into()) } else { Ok(()) } })
        }
        fn resolve_project_profile(&self, cwd: &Path) -> BoxFuture<'_, ProjectProfileKey> {
            let k = git_remote::key_from_origin(cwd, None);
            Box::pin(async move { k })
        }
    }

    fn fake(fail: bool) -> Fake {
        Fake {
            fail_repair: fail,
            repaired: Mutex::new(vec![]),
        }
    }

    /// 저장소 + 폴더 하나(표지·워크스페이스 기록 포함). `(paths, 폴더 경로 문자열, id)`.
    fn seeded(home: &Path, folder: &Path) -> (Paths, String, String) {
        let paths = Paths::new(&HomeEnv::isolated(home), false);
        std::fs::create_dir_all(folder).unwrap();
        let canon = canonical_workspace_path(folder);
        let id = workspace_id(Path::new(&canon));
        let now = "2026-01-01T00:00:00.000Z";
        let mut d = new_doc(&id, &canon, now);
        d.set_folder_mark(&read_folder_mark(Path::new(&canon)).unwrap(), now);
        std::fs::create_dir_all(paths.sessions_dir(&id)).unwrap();
        write_workspace(&paths, &id, &d).unwrap();
        std::fs::write(paths.workspace_dir(&id).join("turns.jsonl"), "한글\n").unwrap();
        (paths, canon, id)
    }

    fn rename_to(from: &str, to: &Path) -> String {
        std::fs::rename(from, to).unwrap();
        canonical_workspace_path(to)
    }

    // 잡는 결함: 이름을 바꾼 폴더의 기록을 못 이어받아 새 빈 워크스페이스가 생기고, 대화 기록 바이트가 바뀐다.
    #[tokio::test]
    async fn rename_moves_record_and_rewrites_meta_only() {
        let home = tempfile::tempdir().unwrap();
        let work = tempfile::tempdir().unwrap();
        let (paths, old, old_id) = seeded(home.path(), &work.path().join("old"));
        let new = rename_to(&old, &work.path().join("새 이름"));
        let r = take_over_renamed_workspace(&paths, Path::new(&new), &fake(false)).await;
        let new_id = workspace_id(Path::new(&new));
        assert_eq!(
            r,
            TakeoverResult::TookOver {
                from_id: old_id.clone(),
                to_id: new_id.clone()
            }
        );
        assert!(!paths.workspace_dir(&old_id).exists());
        assert_eq!(
            std::fs::read_to_string(paths.workspace_dir(&new_id).join("turns.jsonl")).unwrap(),
            "한글\n"
        );
        let m = read_raw(&paths.workspace_json(&new_id)).unwrap();
        assert_eq!(m["workspaceId"], new_id.as_str());
        assert_eq!(m["workspacePath"], new.as_str());
        assert_eq!(m["title"], "새 이름");
    }

    // 잡는 결함: 표지를 못 읽는 폴더·같은 경로·후보 둘일 때 기록을 옮겨 엉뚱한 프로젝트에 붙는다.
    #[tokio::test]
    async fn none_and_ambiguous_leave_everything() {
        let home = tempfile::tempdir().unwrap();
        let work = tempfile::tempdir().unwrap();
        let (paths, old, old_id) = seeded(home.path(), &work.path().join("old"));
        let none =
            take_over_renamed_workspace(&paths, &work.path().join("missing"), &fake(false)).await;
        assert_eq!(none, TakeoverResult::None);
        let same = take_over_renamed_workspace(&paths, Path::new(&old), &fake(false)).await;
        assert_eq!(same, TakeoverResult::None);
        // 같은 표지의 기록이 하나 더.
        let copy = paths.workspace_dir("copy-0000");
        std::fs::create_dir_all(&copy).unwrap();
        let mut m = read_raw(&paths.workspace_json(&old_id)).unwrap();
        m.insert("workspaceId".into(), json!("copy-0000"));
        m.insert("workspacePath".into(), json!("/elsewhere"));
        write_raw(&copy.join("workspace.json"), &m).unwrap();
        let new = rename_to(&old, &work.path().join("renamed"));
        match take_over_renamed_workspace(&paths, Path::new(&new), &fake(false)).await {
            TakeoverResult::Ambiguous { mut candidates } => {
                candidates.sort();
                assert_eq!(candidates, vec!["copy-0000".to_owned(), old_id.clone()]);
            }
            other => panic!("{other:?}"),
        }
        assert!(
            paths.workspace_dir(&old_id).exists(),
            "후보가 둘이면 옮기지 않는다"
        );
    }

    // 잡는 결함: worktree 복구가 실패한 채 이어받기를 끝났다고 보고하거나, 다음에 열 때 마저 하지 못한다.
    #[tokio::test]
    async fn repair_failure_stops_then_next_open_resumes() {
        let home = tempfile::tempdir().unwrap();
        let work = tempfile::tempdir().unwrap();
        let (paths, old, old_id) = seeded(home.path(), &work.path().join("old"));
        std::fs::create_dir_all(paths.tree_dir(&old_id, "sub-1")).unwrap();
        std::fs::create_dir_all(paths.tree_dir(&old_id, ".hidden")).unwrap();
        let new = rename_to(&old, &work.path().join("renamed"));
        let r = take_over_renamed_workspace(&paths, Path::new(&new), &fake(true)).await;
        assert!(
            matches!(
                r,
                TakeoverResult::Failed {
                    step: "repair-worktrees",
                    ..
                }
            ),
            "{r:?}"
        );
        let new_id = workspace_id(Path::new(&new));
        let m = read_raw(&paths.workspace_json(&new_id)).unwrap();
        assert_eq!(
            m["workspaceId"],
            old_id.as_str(),
            "4단계 전이라 메타는 그대로"
        );
        let ok = fake(false);
        let r = take_over_renamed_workspace(&paths, Path::new(&new), &ok).await;
        assert_eq!(
            r,
            TakeoverResult::Resumed {
                to_id: new_id.clone()
            }
        );
        assert_eq!(ok.repaired.lock().unwrap().len(), 1);
        assert_eq!(
            ok.repaired.lock().unwrap()[0].len(),
            1,
            "숨김 폴더는 복구 대상이 아니다"
        );
        assert_eq!(
            read_raw(&paths.workspace_json(&new_id)).unwrap()["workspaceId"],
            new_id.as_str()
        );
    }

    /// 첫 `repair_worktrees` 호출이 `release`가 올 때까지 멈추는 가짜.
    struct Gated {
        calls: std::sync::atomic::AtomicUsize,
        release: tokio::sync::Notify,
    }

    impl TakeoverDeps for Gated {
        fn read_folder_mark(&self, f: &Path) -> Option<FolderMark> {
            read_folder_mark(f)
        }
        fn repair_worktrees(
            &self,
            _r: &Path,
            _t: Vec<PathBuf>,
        ) -> BoxFuture<'_, Result<(), String>> {
            let n = self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Box::pin(async move {
                if n == 0 {
                    self.release.notified().await;
                }
                Ok(())
            })
        }
        fn resolve_project_profile(&self, cwd: &Path) -> BoxFuture<'_, ProjectProfileKey> {
            let k = git_remote::key_from_origin(cwd, None);
            Box::pin(async move { k })
        }
    }

    // 잡는 결함(재검토 2-1): 같은 새 폴더를 동시에 이어받으면 둘째가 진행 중인 첫째의 중간 상태(폴더는 옮겨졌고 메타는 옛 경로)를
    // 보고 '끊긴 이어받기'로 재개해 worktree 복구·제목 설정을 되풀이하거나 경로 충돌로 돌아간다.
    #[tokio::test]
    async fn concurrent_takeovers_of_one_folder_are_serialized() {
        let home = tempfile::tempdir().unwrap();
        let work = tempfile::tempdir().unwrap();
        let (paths, old, old_id) = seeded(home.path(), &work.path().join("old"));
        std::fs::create_dir_all(paths.tree_dir(&old_id, "sub-1")).unwrap();
        let new = rename_to(&old, &work.path().join("renamed"));
        let deps = std::sync::Arc::new(Gated {
            calls: Default::default(),
            release: tokio::sync::Notify::new(),
        });
        let spawn = |paths: Paths, new: String, deps: std::sync::Arc<Gated>| {
            tokio::spawn(async move {
                take_over_renamed_workspace(&paths, Path::new(&new), &*deps).await
            })
        };
        let t1 = spawn(paths.clone(), new.clone(), deps.clone());
        // 첫째가 복구(2단계)에서 멈출 때까지 기다린 뒤 둘째를 시작한다.
        while deps.calls.load(std::sync::atomic::Ordering::SeqCst) == 0 {
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
        let t2 = spawn(paths.clone(), new.clone(), deps.clone());
        tokio::time::sleep(std::time::Duration::from_millis(150)).await;
        assert!(!t2.is_finished(), "둘째는 첫째가 끝날 때까지 기다린다");
        assert_eq!(
            deps.calls.load(std::sync::atomic::Ordering::SeqCst),
            1,
            "복구를 되풀이하지 않는다"
        );
        deps.release.notify_one();
        let new_id = workspace_id(Path::new(&new));
        assert_eq!(
            t1.await.unwrap(),
            TakeoverResult::TookOver {
                from_id: old_id,
                to_id: new_id
            }
        );
        assert_eq!(
            t2.await.unwrap(),
            TakeoverResult::None,
            "이미 끝난 이어받기는 되풀이하지 않는다"
        );
        assert_eq!(deps.calls.load(std::sync::atomic::Ordering::SeqCst), 1);
    }

    // 잡는 결함(묶음 A 5): 다른 폴더의 이어받기가 도는 동안(전역 직렬화를 쥐고 worktree 복구 중) 기록 경로·표지가 그대로인
    // 정상 재등록까지 그 이어받기가 끝나기를 기다린다.
    // 잡는 결함(묶음 A 수정 2): 기록이 없는 새 폴더의 '후보 없음'을 직렬화 밖에서 확정해, 진행 중 이어받기와 겹친 같은 폴더의
    // 다음 이동 등록이 후보를 놓치고 빈 기록을 만든다. 새 폴더는 진행 중 이어받기가 끝난 뒤에 판정한다.
    #[tokio::test]
    async fn only_steady_registration_skips_the_takeover_serial() {
        let home = tempfile::tempdir().unwrap();
        let work = tempfile::tempdir().unwrap();
        let (paths, old, old_id) = seeded(home.path(), &work.path().join("old"));
        std::fs::create_dir_all(paths.tree_dir(&old_id, "sub-1")).unwrap();
        let new = rename_to(&old, &work.path().join("renamed"));
        let (_, steady, _) = seeded(home.path(), &work.path().join("steady"));
        let fresh = work.path().join("fresh");
        std::fs::create_dir_all(&fresh).unwrap();
        let fresh = canonical_workspace_path(&fresh);
        let deps = std::sync::Arc::new(Gated {
            calls: Default::default(),
            release: tokio::sync::Notify::new(),
        });
        // 끝난 순서(0부터).
        let order = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let t1 = {
            let (paths, new, deps, order) =
                (paths.clone(), new.clone(), deps.clone(), order.clone());
            tokio::spawn(async move {
                let r = take_over_renamed_workspace(&paths, Path::new(&new), &*deps).await;
                (r, order.fetch_add(1, std::sync::atomic::Ordering::SeqCst))
            })
        };
        while deps.calls.load(std::sync::atomic::Ordering::SeqCst) == 0 {
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
        let r = tokio::time::timeout(
            std::time::Duration::from_secs(10),
            take_over_renamed_workspace(&paths, Path::new(&steady), &fake(false)),
        )
        .await
        .expect("정상 재등록이 진행 중인 이어받기를 기다렸다");
        assert_eq!(r, TakeoverResult::None);
        let t2 = {
            let (paths, fresh, order) = (paths.clone(), fresh.clone(), order.clone());
            tokio::spawn(async move {
                let r = take_over_renamed_workspace(&paths, Path::new(&fresh), &fake(false)).await;
                (r, order.fetch_add(1, std::sync::atomic::Ordering::SeqCst))
            })
        };
        // 직렬화 밖에서 판정한다면 새 폴더 등록은 여기서 끝난다(이 시험은 단일 스레드 런타임이라 차례를 넘겨야 돈다).
        for _ in 0..10 {
            tokio::task::yield_now().await;
        }
        deps.release.notify_one();
        let (r1, o1) = t1.await.unwrap();
        let (r2, o2) = t2.await.unwrap();
        assert!(matches!(r1, TakeoverResult::TookOver { .. }), "{r1:?}");
        assert_eq!(r2, TakeoverResult::None);
        assert!(
            o1 < o2,
            "새 폴더 등록이 진행 중인 이어받기보다 먼저 판정을 끝냈다"
        );
    }

    // 잡는 결함(재검토 2-1): A→B→C로 옮길 때 중간 폴더(B 이름)의 메타가 아직 옛 id(A)를 적고 있으면, 후보 id로 경로를 만들어
    // 존재하지 않는 A 자리를 옮기려다 실패한다. 물리 폴더 이름으로 옮겨야 한다.
    #[tokio::test]
    async fn chained_move_uses_the_physical_directory_name() {
        let home = tempfile::tempdir().unwrap();
        let work = tempfile::tempdir().unwrap();
        let (paths, a, id_a) = seeded(home.path(), &work.path().join("a"));
        // A→B 이어받기가 1단계(폴더 이동)만 끝난 상태: 폴더 이름은 B의 id, 메타는 아직 A.
        let id_b = "b-mid1";
        std::fs::rename(paths.workspace_dir(&id_a), paths.workspace_dir(id_b)).unwrap();
        // 그 사이 프로젝트 폴더는 C로 옮겨졌다.
        let c = rename_to(&a, &work.path().join("c"));
        let r = take_over_renamed_workspace(&paths, Path::new(&c), &fake(false)).await;
        let id_c = workspace_id(Path::new(&c));
        assert_eq!(
            r,
            TakeoverResult::TookOver {
                from_id: id_b.to_owned(),
                to_id: id_c.clone()
            }
        );
        assert!(!paths.workspace_dir(id_b).exists());
        let m = read_raw(&paths.workspace_json(&id_c)).unwrap();
        assert_eq!(m["workspaceId"], id_c.as_str());
        assert_eq!(m["workspacePath"], c.as_str());
    }

    // 잡는 결함(후속): 옛 형식 이전이 끊긴 경로 키 프로젝트 기억을 이어받기로 옮겨도 저널이 옛 키를 가리켜, 다음 이전 재개가
    // 옛 키 자리를 되살리고 남은 원본을 다시 배정해 같은 기억이 둘이 된다.
    #[tokio::test]
    async fn pending_memory_journal_follows_the_moved_project_dir() {
        use crate::memory::migrate::{Stop, migrate_legacy, migrate_with};
        let home = tempfile::tempdir().unwrap();
        let work = tempfile::tempdir().unwrap();
        let (paths, old, _id) = seeded(home.path(), &work.path().join("old"));
        let old_key = git_remote::profile_id_for_path(Path::new(&old));
        let docs = paths.project_docs_dir(&old_key);
        std::fs::create_dir_all(docs.join("workflows")).unwrap();
        for n in ["a-0aaaaaa", "b-0bbbbbb"] {
            std::fs::write(
                docs.join(format!("workflows/{n}.md")),
                format!("# t\n\n## Summary\n\n{n}\n\n## Details\n\n본문\n"),
            )
            .unwrap();
        }
        let stop = |s: Stop| s == Stop::AfterWrite(0);
        assert!(migrate_with(&paths, "20260102-030405", &stop).is_err());

        let new = rename_to(&old, &work.path().join("renamed"));
        let r = take_over_renamed_workspace(&paths, Path::new(&new), &fake(false)).await;
        assert!(matches!(r, TakeoverResult::TookOver { .. }), "{r:?}");
        let new_key = git_remote::profile_id_for_path(Path::new(&new));
        assert!(paths.project_dir(&new_key).exists() && !paths.project_dir(&old_key).exists());

        migrate_legacy(&paths, "20990101-000000").unwrap();
        assert!(
            !paths.project_dir(&old_key).exists(),
            "옛 키 자리를 되살리지 않는다"
        );
        assert!(
            !paths.migrate_backup_dir("20990101-000000").exists(),
            "원본을 새 이전에 다시 배정하지 않는다"
        );
        let mut names: Vec<String> = std::fs::read_dir(paths.project_docs_dir(&new_key))
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        assert_eq!(names, ["a.md", "b.md"], "같은 기억이 둘이 되지 않는다");
    }
}
