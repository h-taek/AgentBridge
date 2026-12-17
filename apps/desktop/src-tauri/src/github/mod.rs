//! `github_*` 명령(spec/02 6.7절, 계획 D7). 사용자의 `gh` 로그인으로 GitHub를 읽고 쓴다. `lib.rs`는 고치지 않고 이 모듈의
//! `handler`·`init`·`on_exit`만 채운다.
//!
//! 갱신은 화면이 요청할 때만 읽는다(패널을 열 때·창 초점·새로고침). 감시·폴링은 없어서 관리 상태도 없다.

mod checks;
mod gh;
mod lists;
mod pr;
mod repo;

#[cfg(test)]
mod tests;

use tauri::{AppHandle, Runtime, ipc::Invoke};

use crate::error::AppResult;

use gh::Gh;
use lists::{IssueDetail, Overview};
use pr::{PrDetail, PrFile, Versions};
use repo::Context;

pub fn handler<R: Runtime>() -> impl Fn(Invoke<R>) -> bool + Send + Sync + 'static {
    tauri::generate_handler![
        github_context,
        github_overview,
        github_issue,
        github_pr_files,
        github_pr_detail,
        github_pr_file_versions,
        github_pr_checkout,
        github_pr_review,
        github_pr_comment,
        github_merge_method,
        github_pr_merge,
    ]
}

/// 앱을 만들 때 한 번 부른다. 관리 상태·백그라운드 작업이 없다.
pub fn init<R: Runtime>(_app: &AppHandle<R>) -> AppResult<()> {
    Ok(())
}

/// 앱이 끝날 때 한 번 부른다.
pub fn on_exit<R: Runtime>(_app: &AppHandle<R>) {}

#[tauri::command]
async fn github_context(cwd: String) -> AppResult<Context> {
    repo::context(&Gh::system(), &cwd).await
}

#[tauri::command]
async fn github_overview(cwd: String) -> AppResult<Overview> {
    lists::overview(&Gh::system(), &cwd).await
}

#[tauri::command]
async fn github_issue(cwd: String, number: u64) -> AppResult<IssueDetail> {
    lists::issue(&Gh::system(), &cwd, number).await
}

#[tauri::command]
async fn github_pr_files(cwd: String, number: u64) -> AppResult<Vec<PrFile>> {
    pr::files(&Gh::system(), &cwd, number).await
}

#[tauri::command]
async fn github_pr_detail(cwd: String, number: u64) -> AppResult<PrDetail> {
    pr::detail(&Gh::system(), &cwd, number).await
}

/// diff 탭이 받는 두 쪽(`git_file_versions`와 같은 모양): 합치는 브랜치와의 공통 조상 시점 ↔ PR 머리.
#[tauri::command]
async fn github_pr_file_versions(cwd: String, number: u64, path: String) -> AppResult<Versions> {
    pr::file_versions(&Gh::system(), &cwd, number, &path).await
}

#[tauri::command]
async fn github_pr_checkout(cwd: String, number: u64) -> AppResult<()> {
    pr::checkout(&Gh::system(), &cwd, number).await
}

/// `kind`: `comment` · `approve` · `request-changes`.
#[tauri::command]
async fn github_pr_review(cwd: String, number: u64, kind: String, body: String) -> AppResult<()> {
    pr::review(&Gh::system(), &cwd, number, &kind, &body).await
}

#[tauri::command]
async fn github_pr_comment(cwd: String, number: u64, body: String) -> AppResult<()> {
    pr::comment(&Gh::system(), &cwd, number, &body).await
}

/// 이 레포에서 쓸 병합 방식(`merge` · `squash` · `rebase`). 병합 확인 창이 보이고, 그 값을 `github_pr_merge`에 되넘긴다.
#[tauri::command]
async fn github_merge_method(cwd: String) -> AppResult<String> {
    pr::merge_method(&Gh::system(), &cwd).await
}

#[tauri::command]
async fn github_pr_merge(cwd: String, number: u64, method: String) -> AppResult<()> {
    pr::merge(&Gh::system(), &cwd, number, &method).await
}
