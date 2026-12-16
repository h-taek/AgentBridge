//! 서브 정리(spec/02 4.13절). 부르는 자리(`agent close`, 라운드 정리, 세션 삭제, 고아 청소)는 여럿이어도 하는 일은
//! 이것 하나다. 순서가 고정이다: PTY 끝내기 → (worktree가 있으면) 마감 커밋 → worktree 폴더 → 브랜치 → 기록 → 영수증.
//!
//! 중간에 실패하면 되돌리지 않고 멈춘 단계와 남은 단계를 영수증에 적는다. 같은 정리를 다시 부르면 남은 단계부터 이어간다:
//! 격리 여부는 worktree 폴더, `agentbridge/<이름>` 브랜치, 정리 진행 기록 가운데 하나라도 남아 있는가로 본다. 진행 기록은
//! worktree 폴더를 지우기 전에 영수증 재료(변경 요약·되살리기 SHA·마감 커밋 여부)를 담아 쓴다 — 폴더와 브랜치를 지운 뒤
//! 멈췄거나 core가 죽어도 다시 부른 정리가 같은 되살리기 SHA를 내고, 저장소를 못 읽으면 브랜치를 확인할 때까지 멈춘다.
//! 진행 기록은 `run`이 지우지 않는다. 부르는 쪽이 영수증을 core 로그에 남긴 뒤 `finish_progress`로 지운다 — 기록에 정리
//! 표시가 남은 뒤 그 사이에 죽어도 `recover_leftover`가 남은 기록의 영수증을 로그에 남기고 지운다.

use std::io::ErrorKind;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::error::CoreError;
use crate::git::{self, AGENT_BRANCH_PREFIX};
use crate::registry::BoxFuture;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Pty,
    Commit,
    Worktree,
    Branch,
    Record,
}

impl Step {
    fn label(self) -> &'static str {
        match self {
            Step::Pty => "pty",
            Step::Commit => "commit",
            Step::Worktree => "worktree",
            Step::Branch => "branch",
            Step::Record => "record",
        }
    }
}

/// 정리 영수증.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Receipt {
    pub name: String,
    /// 지울 worktree나 브랜치가 있었는가.
    pub isolated: bool,
    /// 지우기 전에 모은 변경 요약. 못 읽었으면 없다.
    pub changed_files: Option<u64>,
    pub insertions: u64,
    pub deletions: u64,
    pub untracked: u64,
    /// 복구 식별자: 마감 커밋을 했으면 그 SHA, 아니면 지우기 전 HEAD.
    pub recovery_sha: Option<String>,
    /// 마감 커밋을 만들었는가.
    pub sealed: bool,
    pub ok: bool,
    pub failed_at: Option<Step>,
    pub error: Option<String>,
    pub remaining: Vec<Step>,
}

impl Receipt {
    /// 아직 아무것도 하지 않은 영수증(여섯 단계가 모두 남았다).
    fn new(name: &str) -> Receipt {
        Receipt {
            name: name.to_owned(),
            isolated: true,
            changed_files: None,
            insertions: 0,
            deletions: 0,
            untracked: 0,
            recovery_sha: None,
            sealed: false,
            ok: false,
            failed_at: None,
            error: None,
            remaining: vec![
                Step::Pty,
                Step::Commit,
                Step::Worktree,
                Step::Branch,
                Step::Record,
            ],
        }
    }
}

/// 정리 진행 기록: 지우기 전에 모은 영수증 재료.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Progress {
    changed_files: Option<u64>,
    insertions: u64,
    deletions: u64,
    untracked: u64,
    recovery_sha: Option<String>,
    sealed: bool,
}

impl Progress {
    fn of(r: &Receipt) -> Progress {
        Progress {
            changed_files: r.changed_files,
            insertions: r.insertions,
            deletions: r.deletions,
            untracked: r.untracked,
            recovery_sha: r.recovery_sha.clone(),
            sealed: r.sealed,
        }
    }

    fn apply(self, r: &mut Receipt) {
        r.changed_files = self.changed_files;
        r.insertions = self.insertions;
        r.deletions = self.deletions;
        r.untracked = self.untracked;
        r.recovery_sha = self.recovery_sha;
        r.sealed = self.sealed;
    }
}

fn read_progress(p: &Path) -> Result<Option<Progress>, CoreError> {
    match std::fs::read(p) {
        Ok(b) => serde_json::from_slice(&b).map(Some).map_err(|e| {
            CoreError::failed(format!(
                "정리 진행 기록을 읽지 못했다 ({}): {e}",
                p.display()
            ))
        }),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

/// 정리 대상.
pub struct Target<'a> {
    pub name: &'a str,
    /// 원본 저장소(워크스페이스 폴더).
    pub repo: &'a Path,
    /// `<워크스페이스 데이터>/trees/<이름>`.
    pub tree: &'a Path,
    /// 정리 진행 기록 파일. 세션 기록이 없는 고아 청소는 없다.
    pub progress: Option<&'a Path>,
}

/// PTY 끝내기와 기록 표시(부르는 쪽마다 다르다 — 고아 청소는 둘 다 없다).
pub struct Hooks<'a> {
    pub stop: Box<dyn FnOnce() -> BoxFuture<'a, Result<(), CoreError>> + Send + 'a>,
    pub record: Box<dyn FnOnce() -> BoxFuture<'a, Result<(), CoreError>> + Send + 'a>,
}

/// 없음이 확인된 경로인가(권한 오류 같은 조회 실패는 없음이 아니다).
fn absent(p: &Path) -> bool {
    matches!(std::fs::symlink_metadata(p), Err(e) if e.kind() == ErrorKind::NotFound)
}

/// 파일만 보고 git 저장소가 아님을 가를 수 있는가: 저장소 폴더가 없거나, 그 폴더와 위 폴더 어디에도 `.git`이 없다
/// (워크스페이스는 저장소의 하위 폴더일 수 있다). 없음이 확인된 경우만이다 — 못 읽으면 git에게 묻는다.
fn plainly_not_git(repo: &Path) -> bool {
    match std::fs::metadata(repo) {
        Err(e) => e.kind() == ErrorKind::NotFound,
        Ok(_) => repo.ancestors().all(|d| absent(&d.join(".git"))),
    }
}

/// 정리 여섯 단계(영수증까지). 실패는 영수증에 담는다.
pub async fn run(t: Target<'_>, hooks: Hooks<'_>) -> Receipt {
    let mut r = Receipt::new(t.name);
    let fail = |mut r: Receipt, step: Step, e: CoreError| {
        r.failed_at = Some(step);
        r.error = Some(e.message);
        r
    };
    let done = |r: &mut Receipt, step: Step| r.remaining.retain(|s| *s != step);

    // 0. 무엇이 남았나. 진행 기록이나 worktree 폴더를 못 읽었거나 브랜치를 묻지 못했으면 '없음'으로 여기지 않고 아무것도
    // 하기 전에 멈춘다(남은 브랜치를 놓친 채 정리 표시를 남기지 않게). 셋 다 없고 파일로 git 저장소가 아님을 가를 수 있으면
    // 격리를 안 쓴 서브다(git을 부르지 않는다 — git이 안 돌거나 저장소 폴더가 사라져도 정리된다).
    let saved = match t.progress.map(read_progress).transpose() {
        Ok(s) => s.flatten(),
        Err(e) => return fail(r, Step::Pty, e),
    };
    let tree_exists = match std::fs::metadata(t.tree) {
        Ok(m) => m.is_dir(),
        Err(e) if e.kind() == ErrorKind::NotFound => false,
        Err(e) => return fail(r, Step::Pty, e.into()),
    };
    let branches = if !tree_exists && saved.is_none() && plainly_not_git(t.repo) {
        Ok(vec![])
    } else {
        git::list_agent_branches(t.repo).await
    };
    let branch_exists = match branches {
        Ok(b) => b.iter().any(|n| n == t.name),
        Err(e) => return fail(r, Step::Pty, e),
    };
    r.isolated = tree_exists || branch_exists || saved.is_some();
    if !r.isolated {
        r.remaining = vec![Step::Pty, Step::Record];
    }

    // 1. PTY. 조회와 삭제 사이에 서브가 더 커밋해 영수증이 옛 값이 되지 않게 먼저 끝낸다.
    if let Err(e) = (hooks.stop)().await {
        return fail(r, Step::Pty, e);
    }
    done(&mut r, Step::Pty);

    if r.isolated {
        // 2. 영수증 재료를 모으고, 더러우면 마감 커밋. 폴더가 남았으면 늘 다시 본다(멈춘 뒤 서브를 다시 열어 더 고쳤을 수
        // 있다). 그사이 바뀐 것이 없으면 마감 커밋 뒤라 깨끗하게 나오므로 진행 기록의 재료를 잇는다.
        if tree_exists {
            let sealed = async {
                let s = git::summarize_worktree(t.tree).await?;
                r.changed_files = Some(s.changed_files);
                r.insertions = s.insertions;
                r.deletions = s.deletions;
                r.untracked = s.untracked;
                r.recovery_sha = Some(s.head);
                if s.dirty
                    && let Some(sha) =
                        git::commit_all(t.tree, &format!("agentbridge: {} 마감", t.name)).await?
                {
                    r.recovery_sha = Some(sha);
                    r.sealed = true;
                }
                Ok::<(), CoreError>(())
            }
            .await;
            if let Err(e) = sealed {
                return fail(r, Step::Commit, e);
            }
            if let Some(s) = saved
                && !r.sealed
                && s.recovery_sha == r.recovery_sha
            {
                s.apply(&mut r);
            }
        } else if let Some(s) = saved {
            s.apply(&mut r);
        } else if branch_exists {
            // 진행 기록이 없던 때 폴더를 지운 뒤 브랜치에서 멈췄던 정리다. 지우기 전에 브랜치 끝을 복구 식별자로 잡는다.
            match git::branch_head(t.repo, t.name).await {
                Ok(sha) => r.recovery_sha = Some(sha),
                Err(e) => return fail(r, Step::Commit, e),
            }
        }
        if let Some(p) = t.progress {
            let json = serde_json::to_vec(&Progress::of(&r)).expect("진행 기록 직렬화");
            if let Err(e) = crate::fsutil::atomic_write(p, &json) {
                return fail(r, Step::Commit, e.into());
            }
        }
        done(&mut r, Step::Commit);
        // 3. worktree 폴더. 폴더가 이미 없으면 남은 연결만 걷는다(브랜치 삭제가 '쓰는 중'으로 막히지 않게).
        let removed = if tree_exists {
            git::remove_worktree(t.repo, t.tree).await
        } else {
            git::prune_worktrees(t.repo).await
        };
        if let Err(e) = removed {
            return fail(r, Step::Worktree, e);
        }
        done(&mut r, Step::Worktree);
        // 4. 브랜치. 폴더와 늘 함께 지운다.
        if branch_exists && let Err(e) = git::delete_branch(t.repo, t.name).await {
            return fail(r, Step::Branch, e);
        }
        done(&mut r, Step::Branch);
    }

    // 5. 기록 폴더를 지우고 기록에 닫힘·정리 표시. 진행 기록은 지우지 않는다(`finish_progress` 참고).
    if let Err(e) = (hooks.record)().await {
        return fail(r, Step::Record, e);
    }
    done(&mut r, Step::Record);
    r.ok = true;
    r
}

/// 끝난 정리의 진행 기록을 지운다. 영수증을 core 로그에 남긴 *뒤*에 지운다 — 되살리기 SHA가 영수증에만 있으므로, 로그에
/// 남기기 전에 기록이 사라지면 그 사이에 죽었을 때 SHA를 되찾을 길이 없다. 지우지 못하면 경고만 하고 남긴다
/// (`recover_leftover`가 다음에 다시 처리한다).
pub fn finish_progress(progress: &Path, r: &Receipt) {
    tracing::info!(name = r.name, "서브 정리 영수증:\n{}", render(r));
    discard(&r.name, progress);
}

fn discard(name: &str, progress: &Path) {
    match std::fs::remove_file(progress) {
        Ok(()) => {}
        Err(e) if e.kind() == ErrorKind::NotFound => {}
        Err(e) => tracing::warn!(name, "정리 진행 기록을 지우지 못했다: {e}"),
    }
}

/// 정리 표시가 이미 남은 서브에 남아 있는 진행 기록을 처리한다: 거기 담긴 영수증을 로그에 남기고 지운다. 기록이 없으면
/// 없음을 돌려주고, 읽지 못하면(깨진 JSON 등) 남겨 둔 채 오류를 돌려준다. 남은 기록이 있었으면 그 영수증을 돌려준다.
pub fn recover_leftover(name: &str, progress: &Path) -> Result<Option<Receipt>, CoreError> {
    let Some(saved) = read_progress(progress)? else {
        return Ok(None);
    };
    let mut r = Receipt::new(name);
    saved.apply(&mut r);
    r.ok = true;
    r.remaining.clear();
    tracing::info!(
        name,
        "정리 표시 뒤 남은 진행 기록의 영수증을 로그에 남긴다:\n{}",
        render(&r)
    );
    discard(name, progress);
    Ok(Some(r))
}

/// 6. 영수증 글(spec/02 4.13절).
pub fn render(r: &Receipt) -> String {
    let mut out = vec![];
    if !r.isolated {
        out.push(format!(
            "{}을 정리했다. 격리를 안 쓴 서브라 지운 폴더와 브랜치가 없다.",
            r.name
        ));
    } else {
        let changed = match r.changed_files {
            None => "변경 내역을 못 읽었다".to_owned(),
            Some(n) => {
                let mut s = format!("파일 {n}개 변경(+{}/-{})", r.insertions, r.deletions);
                if r.untracked > 0 {
                    s.push_str(&format!(", 새 파일 {}개", r.untracked));
                }
                s
            }
        };
        out.push(format!("{}을 정리했다 — {changed}.", r.name));
        out.push(format!(
            "  폴더 trees/{}와 브랜치 {AGENT_BRANCH_PREFIX}{}를 지웠다.",
            r.name, r.name
        ));
        if let Some(sha) = &r.recovery_sha {
            out.push(format!(
                "  되살리려면: git checkout -b {}-복구 {sha}{}",
                r.name,
                if r.sealed {
                    "  (마감 커밋을 만들어 두었다)"
                } else {
                    ""
                }
            ));
        }
    }
    if !r.ok {
        out.push(format!(
            "  {} 단계에서 멈췄다: {}",
            r.failed_at.map_or("?", Step::label),
            r.error.as_deref().unwrap_or("")
        ));
        out.push(format!(
            "  남은 것: {}. 같은 정리를 다시 부르면 이어서 한다.",
            r.remaining
                .iter()
                .map(|s| s.label())
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    out.join("\n")
}

/// 라운드 정리 후보.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoundCandidate {
    pub session_id: String,
    pub name: String,
    pub merged_at: Option<String>,
    pub cleaned_at: Option<String>,
    pub round_kept_at: Option<String>,
}

/// 라운드 정리: 정리 안 된 서브 가운데 아직 남겨진 적 없는 것 중 가장 최근에 머지한 하나만 남기고 나머지를 지운다
/// (spec/02 4.13절). `(지울 것, 남길 것)`.
pub fn plan_round(children: &[RoundCandidate]) -> (Vec<RoundCandidate>, Option<RoundCandidate>) {
    let live: Vec<&RoundCandidate> = children.iter().filter(|c| c.cleaned_at.is_none()).collect();
    // 같은 시각이면 뒤에 온 것(옛 `sort().pop()`와 같다).
    let keep = live
        .iter()
        .filter(|c| c.merged_at.is_some() && c.round_kept_at.is_none())
        .fold(None::<&&RoundCandidate>, |best, c| match best {
            Some(b) if b.merged_at > c.merged_at => Some(b),
            _ => Some(c),
        })
        .map(|c| (*c).clone());
    let remove = live
        .into_iter()
        .filter(|c| keep.as_ref().is_none_or(|k| k.session_id != c.session_id))
        .cloned()
        .collect();
    (remove, keep)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    fn golden(name: &str) -> Vec<Value> {
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/golden/git")
            .join(name);
        serde_json::from_slice(&std::fs::read(p).unwrap()).unwrap()
    }

    fn step(s: &str) -> Step {
        match s {
            "pty" => Step::Pty,
            "commit" => Step::Commit,
            "worktree" => Step::Worktree,
            "branch" => Step::Branch,
            _ => Step::Record,
        }
    }

    // 잡는 결함: 영수증 글이 spec/02 4.13절과 달라진다(격리 아님 문구, 새 파일 항목·마감 커밋 문구는 있을 때만, 변경 내역을
    // 못 읽음, 멈춘 단계와 남은 단계).
    // 기대값 출처: TS `renderReceipt` 정답.
    #[test]
    fn receipt_matches_golden() {
        for c in golden("receipts.json") {
            let r = &c["receipt"];
            let receipt = Receipt {
                name: r["name"].as_str().unwrap().to_owned(),
                isolated: r["isolated"].as_bool().unwrap(),
                changed_files: r["changedFiles"].as_u64(),
                insertions: r["insertions"].as_u64().unwrap_or(0),
                deletions: r["deletions"].as_u64().unwrap_or(0),
                untracked: r["untracked"].as_u64().unwrap_or(0),
                recovery_sha: r["recoverySha"].as_str().map(str::to_owned),
                sealed: r["sealed"].as_bool().unwrap(),
                ok: r["ok"].as_bool().unwrap(),
                failed_at: r["failedAt"].as_str().map(step),
                error: r["error"].as_str().map(str::to_owned),
                remaining: r["remaining"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|s| step(s.as_str().unwrap()))
                    .collect(),
            };
            assert_eq!(render(&receipt), c["text"].as_str().unwrap());
        }
    }

    // 잡는 결함: 라운드 정리가 직전 라운드에서 남긴 서브를 또 남기거나(영원히 안 지워짐), 정리된 서브를 다시 지우거나,
    // 가장 최근 머지가 아닌 것을 남긴다.
    // 기대값 출처: TS `planRoundCleanup` 정답.
    #[test]
    fn round_plan_matches_golden() {
        for c in golden("round.json") {
            let children: Vec<RoundCandidate> = c["children"]
                .as_array()
                .unwrap()
                .iter()
                .map(|x| RoundCandidate {
                    session_id: x["sessionId"].as_str().unwrap().to_owned(),
                    name: x["name"].as_str().unwrap().to_owned(),
                    merged_at: x["mergedAt"].as_str().map(str::to_owned),
                    cleaned_at: x["cleanedAt"].as_str().map(str::to_owned),
                    round_kept_at: x["roundKeptAt"].as_str().map(str::to_owned),
                })
                .collect();
            let (remove, keep) = plan_round(&children);
            let remove: Vec<&str> = remove.iter().map(|r| r.session_id.as_str()).collect();
            assert_eq!(serde_json::json!(remove), c["remove"]);
            assert_eq!(
                keep.map(|k| k.session_id),
                c["keep"].as_str().map(str::to_owned)
            );
        }
    }

    fn sh(dir: &Path, args: &[&str]) -> String {
        let o = std::process::Command::new("git")
            .args(args)
            .current_dir(dir)
            .output()
            .unwrap();
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        String::from_utf8_lossy(&o.stdout).into_owned()
    }

    fn noop_hooks<'a>(recorded: &'a std::sync::atomic::AtomicBool) -> Hooks<'a> {
        Hooks {
            stop: Box::new(|| Box::pin(async { Ok(()) })),
            record: Box::new(move || {
                Box::pin(async move {
                    recorded.store(true, std::sync::atomic::Ordering::SeqCst);
                    Ok(())
                })
            }),
        }
    }

    // 잡는 결함: 마감 커밋 전 '더러움'을 HEAD 대비 워킹트리로만 봐서, 스테이징만 하고 파일을 되돌린 작업(인덱스에만 남음)을
    // 깨끗하다고 보고 커밋 없이 worktree를 강제로 지워 그 작업을 잃는다. 진행 기록 없이(고아 청소, 진행 기록이 없던 때 멈춘
    // 정리) 브랜치 삭제가 실패한 뒤 다시 부른 정리가 되살리기 SHA 없이 브랜치를 지워 마감 커밋을 가리킬 길을 잃는다.
    // 기대값 출처: 배치 4 검토 minor 판정 — 더러움에 인덱스를 넣는다. spec/02 4.13절 '다시 부르면 이어간다'·'복구 식별자로
    // 되살린다'.
    #[tokio::test]
    async fn seal_keeps_index_only_change() {
        let d = tempfile::tempdir().unwrap();
        let repo = d.path().join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        sh(&repo, &["init", "-q", "-b", "main"]);
        for (k, v) in [
            ("user.name", "t"),
            ("user.email", "t@t"),
            ("commit.gpgsign", "false"),
        ] {
            sh(&repo, &["config", k, v]);
        }
        std::fs::write(repo.join("a.txt"), "one\n").unwrap();
        sh(&repo, &["add", "-A"]);
        sh(&repo, &["commit", "-qm", "i"]);
        let tree = d.path().join("tree");
        git::add_worktree(&repo, &tree, "t1").await.unwrap();
        std::fs::write(tree.join("a.txt"), "staged\n").unwrap();
        sh(&tree, &["add", "a.txt"]);
        std::fs::write(tree.join("a.txt"), "one\n").unwrap();

        // 다른 worktree가 같은 브랜치를 쓰게 해 첫 정리가 브랜치 단계에서 멈추게 한다(마감 커밋·폴더 삭제는 끝난다).
        let other = d.path().join("other");
        sh(
            &repo,
            &[
                "worktree",
                "add",
                "-f",
                other.to_str().unwrap(),
                "agentbridge/t1",
            ],
        );
        let recorded = std::sync::atomic::AtomicBool::new(false);
        let target = || Target {
            name: "t1",
            repo: &repo,
            tree: &tree,
            progress: None,
        };
        let first = run(target(), noop_hooks(&recorded)).await;
        assert!(
            !first.ok && first.sealed && first.failed_at == Some(Step::Branch),
            "{first:?}"
        );
        let sha = first.recovery_sha.clone().unwrap();
        sh(
            &repo,
            &["worktree", "remove", "--force", other.to_str().unwrap()],
        );
        // 다시 부른 정리(폴더 없음, 브랜치 남음)의 영수증도 같은 되살리기 SHA를 싣는다.
        let r = run(target(), noop_hooks(&recorded)).await;
        assert!(r.ok, "{r:?}");
        assert_eq!(r.recovery_sha.as_deref(), Some(sha.as_str()));
        let log = sh(&repo, &["log", "--format=%H", &sha]);
        let kept = log
            .lines()
            .any(|c| sh(&repo, &["show", &format!("{c}:a.txt")]) == "staged\n");
        assert!(kept, "스테이징한 내용이 마감 커밋 이력에 남는다");
    }

    // 잡는 결함: 브랜치 조회가 실패하면(저장소가 망가짐) '브랜치 없음'으로 여겨 격리 아님으로 정리하고 기록에 정리 표시를
    // 남겨, 남은 브랜치를 다시 정리할 길이 없어진다. git 저장소가 아닌 폴더는 브랜치가 없는 것이 맞다.
    // 기대값 출처: 배치 4 검토 minor 판정. 폴더가 없을 때는 R1-4(비격리로 본다)로 바뀌어 tests/subagents.rs가 본다.
    #[tokio::test]
    async fn branch_lookup_error_stops_cleanup() {
        let d = tempfile::tempdir().unwrap();
        let broken = d.path().join("broken");
        std::fs::create_dir_all(&broken).unwrap();
        sh(&broken, &["init", "-q"]);
        std::fs::write(broken.join(".git/config"), "[core\nbad").unwrap();
        let tree = d.path().join("trees/t1");
        let recorded = std::sync::atomic::AtomicBool::new(false);
        let r = run(
            Target {
                name: "t1",
                repo: &broken,
                tree: &tree,
                progress: None,
            },
            noop_hooks(&recorded),
        )
        .await;
        assert!(
            !r.ok && !recorded.load(std::sync::atomic::Ordering::SeqCst),
            "{r:?}"
        );

        let plain = d.path().join("plain");
        std::fs::create_dir_all(&plain).unwrap();
        let recorded = std::sync::atomic::AtomicBool::new(false);
        let r = run(
            Target {
                name: "t1",
                repo: &plain,
                tree: &tree,
                progress: None,
            },
            noop_hooks(&recorded),
        )
        .await;
        assert!(r.ok && !r.isolated, "{r:?}");
    }

    fn repo_with_tree(d: &Path) -> (std::path::PathBuf, std::path::PathBuf) {
        let repo = d.join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        sh(&repo, &["init", "-q", "-b", "main"]);
        for (k, v) in [
            ("user.name", "t"),
            ("user.email", "t@t"),
            ("commit.gpgsign", "false"),
        ] {
            sh(&repo, &["config", k, v]);
        }
        std::fs::write(repo.join("a.txt"), "one\n").unwrap();
        sh(&repo, &["add", "-A"]);
        sh(&repo, &["commit", "-qm", "i"]);
        (repo, d.join("trees/t1"))
    }

    fn record_fails<'a>() -> Hooks<'a> {
        Hooks {
            stop: Box::new(|| Box::pin(async { Ok(()) })),
            record: Box::new(|| Box::pin(async { Err(CoreError::failed("기록 실패")) })),
        }
    }

    // 잡는 결함: (1) worktree를 지운 뒤 브랜치 삭제에서 멈춘 정리를, 그사이 원본 폴더가 옮겨져 못 찾는다고 '격리 아님'으로
    // 마무리해 격리 브랜치를 남긴 채 정리 표시를 한다. (2) 폴더와 브랜치를 지운 뒤 기록 단계에서 멈춘 정리를 다시 부르면
    // 되살리기 SHA가 메모리에만 있어 잃고 '격리를 안 쓴 서브' 영수증을 낸다.
    // 기대값 출처: spec/02 4.13절 '같은 정리를 다시 부르면 남은 단계부터 이어간다'·'복구 식별자로 되살린다', F1-1·F1-2 지시.
    #[tokio::test]
    async fn progress_record_carries_receipt_and_stops_without_repo() {
        let d = tempfile::tempdir().unwrap();
        let (repo, tree) = repo_with_tree(d.path());
        std::fs::create_dir_all(tree.parent().unwrap()).unwrap();
        git::add_worktree(&repo, &tree, "t1").await.unwrap();
        std::fs::write(tree.join("a.txt"), "two\n").unwrap();
        let other = d.path().join("other");
        sh(
            &repo,
            &[
                "worktree",
                "add",
                "-f",
                other.to_str().unwrap(),
                "agentbridge/t1",
            ],
        );
        let progress = d.path().join("sessions/s1.cleanup.json");
        let target = |repo| Target {
            name: "t1",
            repo,
            tree: &tree,
            progress: Some(&progress),
        };
        let recorded = std::sync::atomic::AtomicBool::new(false);
        let first = run(target(&repo), noop_hooks(&recorded)).await;
        assert!(
            first.failed_at == Some(Step::Branch) && first.sealed,
            "{first:?}"
        );

        let moved = d.path().join("moved");
        std::fs::rename(&repo, &moved).unwrap();
        let r = run(target(&repo), noop_hooks(&recorded)).await;
        assert!(
            !r.ok && !recorded.load(std::sync::atomic::Ordering::SeqCst),
            "원본을 못 찾으면 브랜치를 확인할 때까지 멈춘다: {r:?}"
        );
        std::fs::rename(&moved, &repo).unwrap();

        sh(
            &repo,
            &["worktree", "remove", "--force", other.to_str().unwrap()],
        );
        let r = run(target(&repo), record_fails()).await;
        assert_eq!(r.failed_at, Some(Step::Record), "{r:?}");
        let r = run(target(&repo), noop_hooks(&recorded)).await;
        assert!(r.ok && r.isolated && r.sealed, "{r:?}");
        assert_eq!(r.recovery_sha, first.recovery_sha);
        assert_eq!(r.changed_files, Some(1));
        assert!(!branches_contain(&repo, "agentbridge/t1"));
        // 정리가 끝나도 `run`은 진행 기록을 지우지 않는다 — 부르는 쪽이 영수증을 로그에 남긴 뒤 `finish_progress`로 지운다.
        assert!(progress.exists());
        finish_progress(&progress, &r);
        assert!(!progress.exists());
    }

    // 잡는 결함: 정리 표시를 남긴 뒤 영수증을 로그에 남기기 전에 죽으면 되살리기 SHA가 사라진다(진행 기록이 이미 지워졌거나,
    // 남았어도 다시 처리할 길이 없다). 깨진 기록을 지워 SHA의 마지막 흔적을 없앤다.
    // 기대값 출처: G2-2 지시 '영수증이 로그에 남을 때까지 진행 기록을 두고, 남은 진행 파일도 멱등하게 처리'.
    #[test]
    fn leftover_progress_yields_receipt_once_and_keeps_broken_file() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("s1.cleanup.json");
        assert!(
            recover_leftover("t1", &p).unwrap().is_none(),
            "기록이 없으면 할 일이 없다"
        );

        std::fs::write(
            &p,
            r#"{"changedFiles":2,"insertions":5,"deletions":1,"untracked":1,"recoverySha":"abc123","sealed":true}"#,
        )
        .unwrap();
        let r = recover_leftover("t1", &p)
            .unwrap()
            .expect("남은 기록의 영수증");
        assert!(
            r.ok && r.isolated && r.sealed && r.remaining.is_empty(),
            "{r:?}"
        );
        assert_eq!(r.recovery_sha.as_deref(), Some("abc123"));
        assert_eq!(r.changed_files, Some(2));
        assert!(!p.exists());
        assert!(
            recover_leftover("t1", &p).unwrap().is_none(),
            "다시 불러도 같다"
        );

        std::fs::write(&p, "{broken").unwrap();
        assert!(recover_leftover("t1", &p).is_err());
        assert!(p.exists(), "읽지 못한 기록은 남긴다");
    }

    fn branches_contain(repo: &Path, branch: &str) -> bool {
        let o = std::process::Command::new("git")
            .args(["branch", "--list", branch])
            .current_dir(repo)
            .output()
            .unwrap();
        !String::from_utf8_lossy(&o.stdout).trim().is_empty()
    }

    // 잡는 결함: worktree 폴더가 없고 원본의 `.git`을 권한 오류로 못 읽을 때 '없음'으로 보아 격리 아님으로 정리 표시를 하고
    // 남은 `agentbridge/<이름>` 브랜치를 놓친다.
    // 기대값 출처: F1-1 지시 '부재가 확인된 경우(NotFound)만 건너뛴다'.
    #[tokio::test]
    async fn unreadable_repo_stops_cleanup() {
        use std::os::unix::fs::PermissionsExt;
        let d = tempfile::tempdir().unwrap();
        let (repo, tree) = repo_with_tree(d.path());
        sh(&repo, &["branch", "agentbridge/t1"]);
        std::fs::set_permissions(&repo, std::fs::Permissions::from_mode(0o600)).unwrap();
        let recorded = std::sync::atomic::AtomicBool::new(false);
        let r = run(
            Target {
                name: "t1",
                repo: &repo,
                tree: &tree,
                progress: None,
            },
            noop_hooks(&recorded),
        )
        .await;
        std::fs::set_permissions(&repo, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(
            !r.ok && !recorded.load(std::sync::atomic::Ordering::SeqCst),
            "{r:?}"
        );
        assert!(branches_contain(&repo, "agentbridge/t1"));
    }
}
