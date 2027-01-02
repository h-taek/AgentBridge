//! `git_*` 명령: 오른쪽 Git 패널의 백엔드(계획 6절 D6.1). 시스템 `git`을 실행해 읽고 쓴다.
//!
//! - 모든 명령의 첫 인자 `cwd`는 패널이 보는 폴더(워크스페이스 폴더나 격리 서브의 worktree)다. 저장소가 아니면
//!   `invalid`(`data.reason: 'not-a-repo'`), 못 찾으면 `tool-missing`이다. 경로는 저장소 맨 위 기준 `/` 구분이다.
//! - `git_watch_set(cwd)`는 그 저장소의 git 디렉터리를 지켜보고, 바뀌면 `git_subscribe`로 받은 채널에 `{ cwd }`를 보낸다.

mod history;
mod ops;
mod repo;
mod run;
mod status;
mod versions;
mod watch;

#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use serde_json::{Value, json};
use tauri::{AppHandle, Manager, Runtime};

use crate::compare::{self, Follow, Which};
use crate::error::AppResult;
use crate::service::{Args, Client, Event, Sink, out, unknown};
use crate::watcher::Hub;

use history::Graph;
use ops::{Branches, Mode};
use status::{Change, Status};

#[derive(Default)]
struct Inner {
    watcher: Hub,
    sinks: watch::Sinks,
    /// 지켜보는 저장소들(폴더 → 작업 트리도 보는지, 감시). 화면의 구독자(Git 패널·파일 패널 표시·열린 diff 탭)가 묶어 보낸다.
    handles: Mutex<HashMap<String, (bool, watch::Handle)>>,
    /// 감시 목록 갱신은 한 번에 하나씩 한다(저장소를 열어 보는 동안 다음 갱신이 끼어들지 않게).
    updating: tokio::sync::Mutex<()>,
    /// 열린 diff 탭이 글을 물어 가는 비교들.
    compared: Arc<compare::Open>,
}

#[derive(Default, Clone)]
pub struct Git(Arc<Inner>);

impl Git {
    /// 파일 감시와 감시 하나를 나눠 쓴다.
    pub fn new(watcher: Hub) -> Self {
        Self(Arc::new(Inner {
            watcher,
            ..Inner::default()
        }))
    }

    /// 감시와 구독을 모두 버린다.
    pub fn clear(&self) {
        self.clear_handles();
        self.0.sinks.clear();
        self.0.compared.clear();
    }

    /// 비교들. PR의 diff(`github`)도 여기 둔다.
    pub fn compared(&self) -> &Arc<compare::Open> {
        &self.0.compared
    }

    fn clear_handles(&self) {
        self.0
            .handles
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
    }
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct WatchItem {
    cwd: String,
    work_tree: bool,
}

async fn git_status(cwd: String) -> AppResult<Status> {
    status::read(&repo::open(&cwd).await?).await
}

/// 작업 트리 맨 위 폴더(`rev-parse --show-toplevel`, 링크를 푼 실제 경로). 상태를 읽지 않는 가벼운 명령이다 —
/// 어느 폴더가 같은 작업 트리에 속하는지만 가를 때 쓴다(브랜치 옮기기를 막는 판정).
async fn git_toplevel(cwd: String) -> AppResult<String> {
    Ok(repo::open(&cwd).await?.top.to_string_lossy().into_owned())
}

async fn git_graph(cwd: String, skip: usize, limit: usize) -> AppResult<Graph> {
    history::graph(&repo::open(&cwd).await?, skip, limit.clamp(1, 500)).await
}

async fn git_commit_files(cwd: String, sha: String) -> AppResult<Vec<Change>> {
    history::commit_files(&repo::open(&cwd).await?, &sha).await
}

async fn git_commit_detail(cwd: String, sha: String) -> AppResult<history::CommitDetail> {
    history::commit_detail(&repo::open(&cwd).await?, &sha).await
}

/// diff 탭이 여는 비교. 화면에는 바뀐 자리와 (많지 않으면) 그 둘레의 글을 보낸다.
async fn git_diff_open(git: &Git, a: &Args) -> AppResult<Value> {
    let repo = repo::open(&a.get::<String>("cwd")?).await?;
    let v = versions::file_versions(
        &repo,
        &a.get::<String>("path")?,
        &a.get::<String>("source")?,
        a.get::<Option<String>>("sha")?.as_deref(),
        a.get::<Option<bool>>("force")?.unwrap_or(false),
        a.get::<Option<String>>("known")?.as_deref(),
    )
    .await?;
    git.compared()
        .answer(v, a.get::<Option<Follow>>("follow")?)
        .await
}

/// 열린 비교의 한쪽에서 `from`(1부터)부터 `count`줄의 글.
async fn git_diff_lines(git: &Git, a: &Args) -> AppResult<Vec<String>> {
    let c = git.compared().get(a.get("id")?)?;
    let (which, from, count): (Which, usize, usize) =
        (a.get("side")?, a.get("from")?, a.get("count")?);
    let whole = a.get::<Option<bool>>("whole")?.unwrap_or(false);
    tauri::async_runtime::spawn_blocking(move || c.lines(which, from, count, whole))
        .await
        .map_err(|e| crate::error::AppError::external(crate::error::IO, e.to_string()))
}

async fn git_stage(cwd: String, paths: Option<Vec<String>>) -> AppResult<()> {
    ops::stage(&repo::open(&cwd).await?, paths.as_deref()).await
}

async fn git_unstage(cwd: String, paths: Option<Vec<String>>) -> AppResult<()> {
    ops::unstage(&repo::open(&cwd).await?, paths.as_deref()).await
}

async fn git_commit(cwd: String, message: String, mode: String) -> AppResult<Value> {
    let repo = repo::open(&cwd).await?;
    let sha = ops::commit(&repo, &message, Mode::parse(&mode)?).await?;
    Ok(json!({ "sha": sha }))
}

/// 지금 브랜치를 푸시한다(Graph 머리 줄의 푸시 단추).
async fn git_push(cwd: String) -> AppResult<()> {
    ops::push(&repo::open(&cwd).await?).await
}

async fn git_branches(cwd: String) -> AppResult<Branches> {
    ops::branches(&repo::open(&cwd).await?).await
}

async fn git_switch(cwd: String, kind: String, name: String) -> AppResult<()> {
    ops::switch(&repo::open(&cwd).await?, &kind, &name).await
}

impl Git {
    /// 감시할 저장소 전부를 정한다. 이미 건 것은 그대로 두고, 빠진 것은 풀고, 새것은 건다. 저장소가 아닌 폴더는 건너뛴다.
    async fn set_watch(&self, items: Vec<WatchItem>) {
        let _one = self.0.updating.lock().await;
        let mut want: HashMap<String, bool> = HashMap::new();
        for i in items {
            *want.entry(i.cwd).or_default() |= i.work_tree;
        }
        let mut keep: HashMap<String, (bool, watch::Handle)> = {
            let mut g = self.0.handles.lock().unwrap_or_else(|e| e.into_inner());
            std::mem::take(&mut *g)
                .into_iter()
                .filter(|(k, (wt, _))| want.get(k) == Some(wt))
                .collect()
        };
        for (cwd, work_tree) in want {
            if keep.contains_key(&cwd) {
                continue;
            }
            let Ok(repo) = repo::open(&cwd).await else {
                continue;
            };
            let wt = if work_tree {
                let tracked = ops::tracked_paths(&repo).await;
                let again = repo.clone();
                Some(watch::WorkTree {
                    top: repo.top.clone(),
                    tracked,
                    reload: Arc::new(move || {
                        tauri::async_runtime::block_on(ops::tracked_paths(&again))
                    }),
                })
            } else {
                None
            };
            let handle = watch::start(
                &self.0.watcher,
                cwd.clone(),
                &repo.git_dir,
                &repo.common_dir,
                wt,
                self.0.sinks.clone(),
            );
            keep.insert(cwd, (work_tree, handle));
        }
        *self.0.handles.lock().unwrap_or_else(|e| e.into_inner()) = keep;
    }

    /// 새 문서(다시 불러오기)가 다시 구독한다: 앞 채널과 감시를 버리고 새 채널을 받는다.
    /// 진행 중인 감시 목록 갱신이 끝난 뒤에 한다 — 갱신이 앞 문서가 보낸 오래된 감시를 도로 넣지 못하게.
    async fn resubscribe(&self, sink: impl Fn(&Value) -> bool + Send + Sync + 'static) {
        let _one = self.0.updating.lock().await;
        self.clear_handles();
        self.0.compared.clear();
        self.0.sinks.replace(sink);
    }
}

/// 감시할 저장소 전부를 정한다(화면이 구독자를 묶어 폴더마다 보낸다). `work_tree`가 참이면 작업 트리의 파일 변경도 본다.
async fn git_watch_set(git: &Git, items: Vec<WatchItem>) -> AppResult<()> {
    git.set_watch(items).await;
    Ok(())
}

/// 명령 하나를 돌린다(`service::run`이 부른다).
pub async fn run(
    git: &Git,
    command: &str,
    a: Args,
    sink: impl Fn() -> AppResult<Sink>,
) -> AppResult<Value> {
    match command {
        "git_status" => out(git_status(a.get("cwd")?).await),
        "git_toplevel" => out(git_toplevel(a.get("cwd")?).await),
        "git_graph" => out(git_graph(a.get("cwd")?, a.get("skip")?, a.get("limit")?).await),
        "git_commit_files" => out(git_commit_files(a.get("cwd")?, a.get("sha")?).await),
        "git_commit_detail" => out(git_commit_detail(a.get("cwd")?, a.get("sha")?).await),
        "git_diff_open" => git_diff_open(git, &a).await,
        "git_diff_lines" => out(git_diff_lines(git, &a).await),
        "git_diff_close" => {
            git.compared().close(a.get("id")?);
            Ok(Value::Null)
        }
        "git_stage" => out(git_stage(a.get("cwd")?, a.get("paths")?).await),
        "git_unstage" => out(git_unstage(a.get("cwd")?, a.get("paths")?).await),
        "git_commit" => out(git_commit(a.get("cwd")?, a.get("message")?, a.get("mode")?).await),
        "git_push" => out(git_push(a.get("cwd")?).await),
        "git_branches" => out(git_branches(a.get("cwd")?).await),
        "git_switch" => out(git_switch(a.get("cwd")?, a.get("kind")?, a.get("name")?).await),
        "git_watch_set" => out(git_watch_set(git, a.get("items")?).await),
        "git_subscribe" => {
            let sink = sink()?;
            git.resubscribe(move |msg| sink(Event::Json(msg.clone())))
                .await;
            Ok(Value::Null)
        }
        _ => Err(unknown(command)),
    }
}

/// 앱을 만들 때 한 번 부른다.
pub fn init<R: Runtime>(_app: &AppHandle<R>) -> AppResult<()> {
    Ok(())
}

/// 앱이 끝날 때 한 번 부른다.
pub fn on_exit<R: Runtime>(app: &AppHandle<R>) {
    if let Some(client) = app.try_state::<Client>() {
        let git = &client.git;
        git.clear();
    }
}
