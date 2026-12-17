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

use std::sync::{Arc, Mutex};

use serde_json::{Value, json};
use tauri::ipc::{Channel, Invoke};
use tauri::{AppHandle, Manager, Runtime, State};

use crate::error::AppResult;

use history::Graph;
use ops::{Branches, Mode};
use status::{Change, Status};
use versions::Versions;

#[derive(Default)]
struct Inner {
    sinks: watch::Sinks,
    handle: Mutex<Option<watch::Handle>>,
}

#[derive(Default, Clone)]
pub struct Git(Arc<Inner>);

impl Git {
    fn set_handle(&self, h: Option<watch::Handle>) {
        *self.0.handle.lock().unwrap_or_else(|e| e.into_inner()) = h;
    }
}

#[tauri::command]
async fn git_status(cwd: String) -> AppResult<Status> {
    status::read(&repo::open(&cwd).await?).await
}

#[tauri::command]
async fn git_graph(cwd: String, skip: usize, limit: usize) -> AppResult<Graph> {
    history::graph(&repo::open(&cwd).await?, skip, limit.clamp(1, 500)).await
}

#[tauri::command]
async fn git_commit_files(cwd: String, sha: String) -> AppResult<Vec<Change>> {
    history::commit_files(&repo::open(&cwd).await?, &sha).await
}

#[tauri::command]
async fn git_file_versions(
    cwd: String,
    path: String,
    source: String,
    sha: Option<String>,
) -> AppResult<Versions> {
    versions::file_versions(&repo::open(&cwd).await?, &path, &source, sha.as_deref()).await
}

#[tauri::command]
async fn git_stage(cwd: String, paths: Option<Vec<String>>) -> AppResult<()> {
    ops::stage(&repo::open(&cwd).await?, paths.as_deref()).await
}

#[tauri::command]
async fn git_unstage(cwd: String, paths: Option<Vec<String>>) -> AppResult<()> {
    ops::unstage(&repo::open(&cwd).await?, paths.as_deref()).await
}

#[tauri::command]
async fn git_commit(cwd: String, message: String, mode: String) -> AppResult<Value> {
    let repo = repo::open(&cwd).await?;
    let sha = ops::commit(&repo, &message, Mode::parse(&mode)?).await?;
    Ok(json!({ "sha": sha }))
}

#[tauri::command]
async fn git_branches(cwd: String) -> AppResult<Branches> {
    ops::branches(&repo::open(&cwd).await?).await
}

#[tauri::command]
async fn git_switch(cwd: String, kind: String, name: String) -> AppResult<()> {
    ops::switch(&repo::open(&cwd).await?, &kind, &name).await
}

/// 이 폴더의 저장소를 감시한다. `work_tree`가 참이면 작업 트리의 파일 변경도 본다. `cwd`가 `None`이면 감시를 푼다(패널이 닫히거나 폴더가 바뀔 때).
#[tauri::command]
async fn git_watch_set(
    git: State<'_, Git>,
    cwd: Option<String>,
    work_tree: Option<bool>,
) -> AppResult<()> {
    let git = git.inner().clone();
    let Some(cwd) = cwd else {
        git.set_handle(None);
        return Ok(());
    };
    let repo = repo::open(&cwd).await;
    let handle = repo.ok().and_then(|r| {
        let top = work_tree.unwrap_or(false).then(|| r.top.clone());
        watch::start(
            cwd,
            &r.git_dir,
            &r.common_dir,
            top.as_deref(),
            git.0.sinks.clone(),
        )
    });
    git.set_handle(handle);
    Ok(())
}

/// 채널을 받는다. 새 문서(다시 불러오기)가 다시 구독하면 앞 채널과 감시는 버린다.
#[tauri::command]
fn git_subscribe(git: State<'_, Git>, channel: Channel<Value>) {
    git.set_handle(None);
    git.0
        .sinks
        .replace(move |msg| channel.send(msg.clone()).is_ok());
}

pub fn handler<R: Runtime>() -> impl Fn(Invoke<R>) -> bool + Send + Sync + 'static {
    tauri::generate_handler![
        git_status,
        git_graph,
        git_commit_files,
        git_file_versions,
        git_stage,
        git_unstage,
        git_commit,
        git_branches,
        git_switch,
        git_watch_set,
        git_subscribe
    ]
}

/// 앱을 만들 때 한 번 부른다.
pub fn init<R: Runtime>(app: &AppHandle<R>) -> AppResult<()> {
    app.manage(Git::default());
    Ok(())
}

/// 앱이 끝날 때 한 번 부른다.
pub fn on_exit<R: Runtime>(app: &AppHandle<R>) {
    if let Some(git) = app.try_state::<Git>() {
        git.set_handle(None);
        git.0.sinks.clear();
    }
}
