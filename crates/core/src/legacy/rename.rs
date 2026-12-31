//! 옛 이름 AgentBridge의 저장 루트와 전역 설정을 한 번에 옮긴다(spec/03 12.3절). `self-install`이 실행 파일을 두기 전에 부른다.
//!
//! 옛 폴더에 표시 파일을 쓰고 통째로 rename한 뒤 나머지 단계를 돈다. 단계는 모두 되풀이해도 결과가 같아서, 끊기면 표시 파일을
//! 보고 처음 단계부터 다시 한다.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use super::names;
use crate::error::CoreError;
use crate::fsutil::atomic_write_preserving;
use crate::git::AGENT_BRANCH_PREFIX;
use crate::harness_delete::process_start_ms;
use crate::paths::HomeEnv;

/// 이전이 끝나지 않았음을 알리는 표시(`<루트>/migrate.json`).
const MARK: &str = "migrate.json";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MoveOutcome {
    /// 옮길 것이 없거나 옮겼다.
    Done,
    /// 아직 다시 불러오지 않은 옛 익스텐션 창이 있어 옮기지 않았다.
    OldWindows,
}

/// 옛 저장 루트를 새 이름으로 바꾼다. 새 루트가 이미 있으면 옮기지 않는다. 옛 루트가 다른 자리를 가리키는 링크면 링크의
/// 이름만 바꾼다(데이터는 사용자가 둔 자리에 남는다).
pub fn move_root(home: &HomeEnv) -> Result<MoveOutcome, CoreError> {
    let new = home.installed_root();
    let old = new.with_file_name(names::ROOT);
    if std::fs::symlink_metadata(&new).is_ok() {
        return Ok(MoveOutcome::Done);
    }
    match std::fs::metadata(&old) {
        Ok(m) if m.is_dir() => {}
        // 링크는 있는데 가리키는 폴더가 없다(빠진 디스크 등). 여기서 새로 시작하면 그 데이터는 다시 옮겨지지 않는다.
        Err(e) if old.is_symlink() => {
            return Err(CoreError::failed(format!(
                "{}가 가리키는 폴더를 열지 못했다: {e}. 디스크를 연결하거나, 옛 데이터를 쓰지 않으려면 이 링크를 지운다",
                old.display()
            )));
        }
        _ => return Ok(MoveOutcome::Done),
    }
    if has_live_old_window(&old) {
        return Ok(MoveOutcome::OldWindows);
    }
    let mark = old.join(MARK);
    let moved = std::fs::write(&mark, "{}\n").and_then(|()| std::fs::rename(&old, &new));
    match moved {
        Ok(()) => Ok(MoveOutcome::Done),
        // 다른 창이 먼저 옮겼다.
        Err(_) if new.join(MARK).exists() => Ok(MoveOutcome::Done),
        Err(e) => {
            let _ = std::fs::remove_file(&mark);
            Err(CoreError::failed(format!(
                "{}를 {}로 옮기지 못했다: {e}",
                old.display(),
                new.display()
            )))
        }
    }
}

/// 옮긴 뒤 남은 단계. `core.lock`을 쥔 채 부른다. 표시가 없으면 아무것도 하지 않는다.
/// 워크스페이스 하나나 설정 파일 하나의 실패는 `logs/core.log`에 남기고 이어 간다. 실패가 있으면 표시를 남겨 다음
/// `self-install`이 다시 한다.
pub fn finish_move(home: &HomeEnv) -> Result<(), CoreError> {
    let root = home.installed_root();
    let mark = root.join(MARK);
    if !mark.exists() {
        return Ok(());
    }
    let mut failures = Vec::new();
    for ws in subdirs(&root.join("workspaces")) {
        if let Err(e) = rewrite_paths(home, &ws) {
            failures.push(format!("{}의 경로: {e}", ws.display()));
        }
        if let Err(e) = relink_worktrees(&ws) {
            failures.push(format!("{}의 worktree: {e}", ws.display()));
        }
    }
    failures.extend(crate::install::remove_old_names(home));
    if failures.is_empty() {
        std::fs::remove_file(&mark)?;
    }
    log_failures(&root, &failures);
    Ok(())
}

// ─── 옛 창 판정 ───

/// 옛 익스텐션은 창마다 `windows/<pid>.json`(`openedAt`)을, 켜진 세션마다 `owner.json`(`acquiredAt`)을 둔다.
fn has_live_old_window(old: &Path) -> bool {
    subdirs(&old.join("workspaces")).iter().any(|ws| {
        let windows = files(&ws.join("windows"));
        let sessions = subdirs(&ws.join("sessions"));
        windows.iter().any(|f| is_live(f, "openedAt"))
            || sessions
                .iter()
                .any(|s| is_live(&s.join("owner.json"), "acquiredAt"))
    })
}

/// 적힌 프로세스가 살아 있는가. 기록보다 늦게 시작한 프로세스는 같은 pid를 다시 쓴 남이다.
fn is_live(file: &Path, at_key: &str) -> bool {
    let Some(v) = read_json(file) else {
        return false;
    };
    let (Some(pid), Some(at)) = (v["pid"].as_u64(), v[at_key].as_u64()) else {
        return false;
    };
    u32::try_from(pid)
        .ok()
        .and_then(process_start_ms)
        .is_some_and(|started| started <= at)
}

// ─── 단계 ───

/// 에이전트가 읽는 요약과 최근 대화에 적힌 옛 루트 경로를 새 루트로 고친다.
fn rewrite_paths(home: &HomeEnv, ws: &Path) -> std::io::Result<()> {
    let new = format!("{}/", home.installed_root().display());
    let old = format!(
        "{}/",
        home.installed_root().with_file_name(names::ROOT).display()
    );
    let mut targets = vec![ws.join("ir.json"), ws.join("turns.jsonl")];
    targets.extend(
        subdirs(&ws.join("sessions"))
            .into_iter()
            .map(|s| s.join("turns.jsonl")),
    );
    for f in targets {
        let text = match std::fs::read_to_string(&f) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e),
        };
        if text.contains(&old) {
            atomic_write_preserving(&f, text.replace(&old, &new).as_bytes())?;
        }
    }
    Ok(())
}

/// 남은 격리 서브의 worktree 연결을 새 경로로 고치고 브랜치를 새 접두사로 바꾼다.
fn relink_worktrees(ws: &Path) -> Result<(), String> {
    let trees = subdirs(&ws.join("trees"));
    let Some(repo) = read_json(&ws.join("workspace.json"))
        .and_then(|v| v["workspacePath"].as_str().map(PathBuf::from))
        .filter(|p| p.is_dir())
    else {
        return Ok(());
    };
    if !trees.is_empty() {
        let mut args = vec!["worktree".to_owned(), "repair".to_owned()];
        args.extend(trees.iter().map(|t| t.to_string_lossy().into_owned()));
        git(&repo, &args)?;
    }
    let old_refs = format!("refs/heads/{}", names::BRANCH_PREFIX);
    let list = ["for-each-ref", "--format=%(refname:short)", &old_refs].map(str::to_owned);
    // git 저장소가 아니면 바꿀 브랜치도 없다.
    let Ok(branches) = git(&repo, &list) else {
        return Ok(());
    };
    for old in branches.lines() {
        if let Some(name) = old.strip_prefix(names::BRANCH_PREFIX) {
            let new = format!("{AGENT_BRANCH_PREFIX}{name}");
            git(&repo, &["branch", "-m", old, &new].map(str::to_owned))?;
        }
    }
    Ok(())
}

fn git(repo: &Path, args: &[String]) -> Result<String, String> {
    let out = Command::new("git")
        .args(args)
        .current_dir(repo)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_owned())
    }
}

fn log_failures(root: &Path, failures: &[String]) {
    use std::io::Write;
    if failures.is_empty() {
        return;
    }
    let dir = root.join("logs");
    let _ = std::fs::create_dir_all(&dir);
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("core.log"))
    {
        for line in failures {
            let _ = writeln!(
                f,
                "{} WARN legacy: 이전 실패 — {line}",
                crate::fsutil::now_iso()
            );
        }
    }
}

fn read_json(file: &Path) -> Option<serde_json::Value> {
    serde_json::from_slice(&std::fs::read(file).ok()?).ok()
}

fn entries(dir: &Path, want_dir: bool) -> Vec<PathBuf> {
    std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir() == want_dir))
        .map(|e| e.path())
        .collect()
}

fn subdirs(dir: &Path) -> Vec<PathBuf> {
    entries(dir, true)
}

fn files(dir: &Path) -> Vec<PathBuf> {
    entries(dir, false)
}
