//! worktree 생성·정리, 임시 인덱스 diff, `apply --check` 뒤 얹기, 격리 안내문(spec/03 3.7절, spec/02 4.9·4.12·4.13절,
//! spec/05 4절).
//!
//! 주인: B4-1. 요청 처리기는 없다(`subagents`가 부른다).
//!
//! git은 셸을 거치지 않고 인자 배열로 부른다(경로에 공백이 있어도 된다). 늘 `-c core.quotepath=false`를 붙여 사람이 읽는
//! 출력(stat, 오류 글)의 한글 경로를 `"\354…"`로 바꾸지 않고, 경로 목록은 `-z`(NUL 구분)로 받아 공백·따옴표·개행이 든
//! 이름도 그대로 읽는다. 환경은 이 프로세스의 것을 쓴다. 조회는 10초,
//! 파일을 푸는 조작(worktree 만들기·마감 커밋·`add -A`·적용)은 120초를 시한으로 둔다. 큰 저장소에서 반쯤 만든 worktree가
//! 남지 않게 하려는 것이다.
//!
//! 패치는 임시 인덱스(`GIT_INDEX_FILE`)로 뜬다. 서브의 인덱스와 워킹트리는 건드리지 않고 미추적·바이너리·파일 모드 변경을
//! 한 번에 담는다. 분기점은 그때그때 git에게 묻는다.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use ergane_platform::process::{GIT_ARGS, Launch, Prepare as _};

use crate::error::CoreError;
use crate::registry::Registry;

/// 서브 브랜치 접두사. 폴더 이름(`trees/<이름>`)에는 붙이지 않는다.
pub const AGENT_BRANCH_PREFIX: &str = "ergane/";
/// 패치 전문의 상한(spec/02 4.12절). 넘으면 파일 경계에서 자른다.
pub const PATCH_LIMIT_BYTES: usize = 50_000;
/// 격리 안내문에 나열하는 누락 경로 상한(spec/05 4.2절).
pub const MAX_LISTED_MISSING: usize = 12;

const READ_LIMIT: Duration = Duration::from_secs(10);
const WRITE_LIMIT: Duration = Duration::from_secs(120);

pub fn register(_r: &mut Registry) {}

// ─── 실행 ───

/// `cwd`에서 돌릴 git. core가 git을 부르는 곳은 모두 이것으로 시작하고, 인자 · 시한 · 결과를 읽는 방법만 저마다 정한다.
pub fn command(cwd: &Path) -> std::process::Command {
    let mut command = std::process::Command::new("git");
    command
        .args(GIT_ARGS)
        .current_dir(cwd)
        .stdin(Stdio::null())
        .prepare(Launch::Child);
    command
}

/// git 하나를 돌려 끝난 결과를 받는다. 띄우지 못했거나 시한을 넘기면 `git <인자> 실패 — …`.
async fn run_raw(
    cwd: &Path,
    args: &[&str],
    env: &[(&str, OsString)],
    limit: Duration,
) -> Result<std::process::Output, CoreError> {
    let mut cmd = tokio::process::Command::from(command(cwd));
    cmd.args(["-c", "core.quotepath=false"])
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    for (k, v) in env {
        cmd.env(k, v);
    }
    match tokio::time::timeout(limit, cmd.output()).await {
        Err(_) => Err(CoreError::failed(format!(
            "{} 실패 — {}초 시간 초과",
            what(args),
            limit.as_secs()
        ))),
        Ok(Err(e)) => Err(CoreError::failed(format!("{} 실패 — {e}", what(args)))),
        Ok(Ok(o)) => Ok(o),
    }
}

fn what(args: &[&str]) -> String {
    format!("git {}", args.join(" "))
}

/// git 하나를 돌려 표준 출력 바이트를 돌려준다. 실패하면 `git <인자> 실패 — <표준 오류>`.
async fn run_bytes(
    cwd: &Path,
    args: &[&str],
    env: &[(&str, OsString)],
    limit: Duration,
) -> Result<Vec<u8>, CoreError> {
    let out = run_raw(cwd, args, env, limit).await?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_owned();
        let detail = if stderr.is_empty() {
            out.status.to_string()
        } else {
            stderr
        };
        return Err(CoreError::failed(format!("{} 실패 — {detail}", what(args))));
    }
    Ok(out.stdout)
}

/// git 하나를 돌려 표준 출력을 글로 돌려준다(사람이 읽는 출력·경로 목록용).
async fn run(
    cwd: &Path,
    args: &[&str],
    env: &[(&str, OsString)],
    limit: Duration,
) -> Result<String, CoreError> {
    let out = run_bytes(cwd, args, env, limit).await?;
    Ok(String::from_utf8_lossy(&out).into_owned())
}

/// `-z` 출력의 NUL로 끊은 조각(빈 조각 뺌).
fn nul_fields(out: &str) -> Vec<&str> {
    out.split('\0').filter(|f| !f.is_empty()).collect()
}

fn lines(out: &str) -> Vec<&str> {
    out.split('\n')
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect()
}

fn path_str(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

// ─── worktree 수명 ───

/// 여기가 git 저장소(작업 트리 안)인가.
pub async fn is_git_repo(dir: &Path) -> bool {
    run(
        dir,
        &["rev-parse", "--is-inside-work-tree"],
        &[],
        READ_LIMIT,
    )
    .await
    .is_ok_and(|o| o.trim() == "true")
}

/// `ergane/` 접두사 브랜치의 이름(접두사를 뗀 것). git 저장소가 아닌 폴더는 브랜치가 없다(빈 목록). 그 밖에 묻지
/// 못하면(폴더가 없음, git 실패) 오류다 — '브랜치 없음'으로 여기면 남은 브랜치를 놓친다.
pub async fn list_agent_branches(repo: &Path) -> Result<Vec<String>, CoreError> {
    let c_locale = [("LC_ALL", OsString::from("C"))];
    let probe = run_raw(repo, &["rev-parse", "--git-dir"], &c_locale, READ_LIMIT).await?;
    if !probe.status.success() {
        let stderr = String::from_utf8_lossy(&probe.stderr);
        if stderr.contains("not a git repository") {
            return Ok(vec![]);
        }
        return Err(CoreError::failed(format!(
            "git rev-parse --git-dir 실패 — {}",
            stderr.trim()
        )));
    }
    let refs = format!("refs/heads/{AGENT_BRANCH_PREFIX}");
    let out = run(
        repo,
        &["for-each-ref", "--format=%(refname:short)", &refs],
        &[],
        READ_LIMIT,
    )
    .await?;
    Ok(lines(&out)
        .into_iter()
        .filter_map(|r| r.strip_prefix(AGENT_BRANCH_PREFIX).map(str::to_owned))
        .collect())
}

/// 지금 HEAD에서 갈라진 브랜치 `ergane/<이름>`로 worktree를 만든다.
pub async fn add_worktree(repo: &Path, tree: &Path, name: &str) -> Result<(), CoreError> {
    let branch = format!("{AGENT_BRANCH_PREFIX}{name}");
    let tree = path_str(tree);
    run(
        repo,
        &["worktree", "add", "-b", &branch, &tree],
        &[],
        WRITE_LIMIT,
    )
    .await
    .map(drop)
}

/// 폴더가 사라진 서브 worktree를 같은 자리에 다시 만든다. 브랜치가 남아 있으면 그것을, 없으면 지금 HEAD에서 갈라진 새
/// 브랜치를 올린다.
pub async fn restore_worktree(repo: &Path, tree: &Path, name: &str) -> Result<(), CoreError> {
    // 폴더만 지웠으면 옛 연결이 남아 같은 자리에 만들지 못한다.
    prune_worktrees(repo).await?;
    if !list_agent_branches(repo).await?.iter().any(|b| b == name) {
        return add_worktree(repo, tree, name).await;
    }
    let branch = format!("{AGENT_BRANCH_PREFIX}{name}");
    let tree = path_str(tree);
    run(repo, &["worktree", "add", &tree, &branch], &[], WRITE_LIMIT)
        .await
        .map(drop)
}

/// `tree`가 이 저장소가 만든 서브 worktree인가: 심링크가 아닌 실제 폴더이고, 저장소의 worktree 목록에 그 절대 경로로
/// 올라 있으며, 그 브랜치가 `ergane/<이름>`이다. 강제로 지우기 전(고아 청소, 만들다 실패한 것 걷기)에 본다.
pub async fn owns_worktree(repo: &Path, tree: &Path, name: &str) -> Result<bool, CoreError> {
    match std::fs::symlink_metadata(tree) {
        Ok(m) if m.is_dir() => {}
        Ok(_) => return Ok(false),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(e) => {
            return Err(CoreError::failed(format!(
                "{}을 읽지 못했다: {e}",
                tree.display()
            )));
        }
    }
    let canon = |p: &Path| ergane_platform::path::real(p).unwrap_or_else(|_| p.to_path_buf());
    let want = canon(tree);
    let branch = format!("refs/heads/{AGENT_BRANCH_PREFIX}{name}");
    let out = run(
        repo,
        &["worktree", "list", "--porcelain", "-z"],
        &[],
        READ_LIMIT,
    )
    .await?;
    for block in out.split("\0\0") {
        let field = |key: &str| block.split('\0').find_map(|l| l.strip_prefix(key));
        if field("worktree ").is_some_and(|p| canon(Path::new(p)) == want) {
            return Ok(field("branch ") == Some(branch.as_str()));
        }
    }
    Ok(false)
}

/// 지우기 전에 모으는 영수증 재료.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorktreeSummary {
    /// 지금 HEAD. 강제로 지운 뒤에도 이 값으로 되살린다.
    pub head: String,
    /// 커밋 안 된 변경(인덱스에만 있는 것, 미추적 포함)이 있는가.
    pub dirty: bool,
    /// HEAD 대비 바뀐 추적 파일 수.
    pub changed_files: u64,
    pub insertions: u64,
    pub deletions: u64,
    pub untracked: u64,
}

pub async fn summarize_worktree(tree: &Path) -> Result<WorktreeSummary, CoreError> {
    let head = run(tree, &["rev-parse", "HEAD"], &[], READ_LIMIT)
        .await?
        .trim()
        .to_owned();
    let numstat = run(tree, &["diff", "--numstat", "HEAD"], &[], READ_LIMIT).await?;
    let (mut changed_files, mut insertions, mut deletions) = (0, 0, 0);
    for line in lines(&numstat) {
        let mut it = line.split('\t');
        let (ins, del) = (it.next().unwrap_or("-"), it.next().unwrap_or("-"));
        changed_files += 1;
        // 바이너리는 숫자 대신 '-'다. 파일 수에만 넣는다.
        insertions += ins.parse::<u64>().unwrap_or(0);
        deletions += del.parse::<u64>().unwrap_or(0);
    }
    let others = run(
        tree,
        &["ls-files", "--others", "--exclude-standard"],
        &[],
        READ_LIMIT,
    )
    .await?;
    let untracked = lines(&others).len() as u64;
    let status = run(tree, &["status", "--porcelain"], &[], READ_LIMIT).await?;
    Ok(WorktreeSummary {
        head,
        dirty: !lines(&status).is_empty(),
        changed_files,
        insertions,
        deletions,
        untracked,
    })
}

/// 인덱스가 HEAD와 다른가(`git diff --cached --quiet`: 0 같음, 1 다름).
async fn index_differs(tree: &Path) -> Result<bool, CoreError> {
    let args = ["diff", "--cached", "--quiet"];
    let out = run_raw(tree, &args, &[], READ_LIMIT).await?;
    match out.status.code() {
        Some(0) => Ok(false),
        Some(1) => Ok(true),
        _ => Err(CoreError::failed(format!(
            "{} 실패 — {}",
            what(&args),
            String::from_utf8_lossy(&out.stderr).trim()
        ))),
    }
}

/// 더러우면 전부 담아 커밋하고 그 SHA를, 깨끗하면 `None`. 인덱스에만 있는 변경이 있으면 그것을 먼저 커밋하고, 그다음
/// 워킹트리 전부(`add -A`)를 커밋한다 — 스테이징한 뒤 파일을 되돌린 작업도 마감 커밋 이력에 남는다. 사용자 훅은
/// 건너뛴다(`--no-verify`) — 지우기 전에 내용을 붙잡아 두는 안전망이라 린트 실패로 작업물이 사라지면 안 된다.
pub async fn commit_all(tree: &Path, message: &str) -> Result<Option<String>, CoreError> {
    let status = run(tree, &["status", "--porcelain"], &[], READ_LIMIT).await?;
    if lines(&status).is_empty() {
        return Ok(None);
    }
    let commit = ["commit", "--no-verify", "-m", message];
    let mut made = false;
    if index_differs(tree).await? {
        run(tree, &commit, &[], WRITE_LIMIT).await?;
        made = true;
    }
    run(tree, &["add", "-A"], &[], WRITE_LIMIT).await?;
    if index_differs(tree).await? {
        run(tree, &commit, &[], WRITE_LIMIT).await?;
        made = true;
    }
    if !made {
        return Ok(None);
    }
    Ok(Some(
        run(tree, &["rev-parse", "HEAD"], &[], READ_LIMIT)
            .await?
            .trim()
            .to_owned(),
    ))
}

/// worktree 폴더를 강제로 지운다(마감 커밋 뒤에도 무시 파일 등으로 '더럽다'고 거절될 수 있다).
pub async fn remove_worktree(repo: &Path, tree: &Path) -> Result<(), CoreError> {
    let tree = path_str(tree);
    run(
        repo,
        &["worktree", "remove", "--force", &tree],
        &[],
        WRITE_LIMIT,
    )
    .await
    .map(drop)
}

/// 폴더가 사라진 worktree의 연결을 걷는다.
pub async fn prune_worktrees(repo: &Path) -> Result<(), CoreError> {
    run(repo, &["worktree", "prune"], &[], READ_LIMIT)
        .await
        .map(drop)
}

/// 브랜치 `ergane/<이름>`의 끝 커밋 SHA.
pub async fn branch_head(repo: &Path, name: &str) -> Result<String, CoreError> {
    let r = format!("refs/heads/{AGENT_BRANCH_PREFIX}{name}");
    Ok(run(repo, &["rev-parse", "--verify", &r], &[], READ_LIMIT)
        .await?
        .trim()
        .to_owned())
}

/// 브랜치 `ergane/<이름>`을 강제로 지운다(머지 여부가 삭제를 정하지 않는다). 다른 worktree에 체크아웃돼 있으면
/// 우회하지 않고 그 자리를 알리는 오류를 낸다.
pub async fn delete_branch(repo: &Path, name: &str) -> Result<(), CoreError> {
    let branch = format!("{AGENT_BRANCH_PREFIX}{name}");
    match run(repo, &["branch", "-D", &branch], &[], READ_LIMIT).await {
        Ok(_) => Ok(()),
        Err(e) => {
            let re = regex::Regex::new(r"(?:checked out at|used by worktree at) '([^']+)'")
                .expect("regex");
            match re.captures(&e.message) {
                Some(c) => Err(CoreError::failed(format!(
                    "브랜치 {branch}를 지울 수 없다 — 다른 worktree({})에 체크아웃돼 있다",
                    &c[1]
                ))),
                None => Err(e),
            }
        }
    }
}

// ─── 격리 안내문 ───

/// worktree를 다시 만든 서브에게 보내는 말. 앞 대화가 본 파일은 옛 것이다.
pub const RESTORED_NOTICE: &str = "This session's worktree had been deleted, so it was created again. Files here may differ from what you saw earlier in this conversation: read them again before you rely on them or edit them. Anything that was not committed is gone, installed dependencies and build output included.";

/// `git status --porcelain --ignored`의 `!!` 행(새 체크아웃에 없는 것). 실패하면 `Err`(안내문을 빼고 띄운다).
pub async fn list_missing_paths(repo: &Path) -> Result<Vec<String>, CoreError> {
    let out = run(
        repo,
        &["status", "--porcelain", "--ignored", "-z"],
        &[],
        READ_LIMIT,
    )
    .await?;
    Ok(ignored_in_status(&out))
}

/// `status --porcelain -z` 레코드에서 `!!` 경로. 레코드는 `XY <경로>`이고, 이름 바꿈·복사(X나 Y가 `R`·`C`)는 상태 없는
/// 이전 경로 필드가 하나 더 붙는다 — 그 필드를 레코드로 읽으면 `!! `로 시작하는 이전 이름이 무시 파일로 잡힌다.
fn ignored_in_status(out: &str) -> Vec<String> {
    let mut fields = out.split('\0');
    let mut ignored = vec![];
    while let Some(record) = fields.next() {
        let (Some(xy), Some(path)) = (record.get(..2), record.get(3..)) else {
            continue;
        };
        if xy.contains(['R', 'C']) {
            fields.next();
        } else if xy == "!!" && !path.is_empty() {
            ignored.push(path.to_owned());
        }
    }
    ignored
}

/// 격리 서브의 첫 프롬프트 앞에 붙는 안내문(spec/05 4.3절).
pub fn isolation_preamble(parent: &Path, worktree: &Path, missing: &[String]) -> String {
    let total = missing.len();
    let shown = missing
        .iter()
        .take(MAX_LISTED_MISSING)
        .cloned()
        .collect::<Vec<_>>()
        .join(", ");
    let missing_line = if total == 0 {
        "Nothing else is gitignored in the original — this checkout has everything git tracks."
            .to_owned()
    } else if total <= MAX_LISTED_MISSING {
        format!("Also missing here (gitignored in the original repo): {shown}.")
    } else {
        format!(
            "Also missing here (gitignored in the original repo), showing {MAX_LISTED_MISSING} of {total} total: {shown}, and more."
        )
    };
    format!(
        "This directory ({}) is a git worktree of the parent repository — a fresh checkout containing only git-tracked files. Untracked and gitignored files from the parent do not exist here.\n\nThe parent repository is at: {}\nRead its instruction files there first (e.g. CLAUDE.md, AGENTS.md, GEMINI.md) — this worktree does not have them.\n\n{missing_line}\n\nSet this directory up yourself: you may install dependencies, copy untracked configuration from the parent and build here. When the work changes something that can be run, leave it ready to run from this directory.",
        ergane_platform::path::stored(worktree),
        ergane_platform::path::stored(parent)
    )
}

// ─── diff ───

/// 워킹트리의 지금 상태를 `base`와 견준 결과.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Snapshot {
    /// `git diff --stat` 출력(끝 공백 뺌).
    pub stat: String,
    /// 적용 가능한 패치 전문(바이트 그대로 — 비UTF-8 텍스트 파일도 얹을 수 있게). 변경이 없으면 비었다.
    pub patch: Vec<u8>,
    /// 바뀐 파일 경로.
    pub files: Vec<String>,
}

/// 임시 인덱스 폴더. 떨어지면 지운다.
struct ScratchDir(PathBuf);

impl ScratchDir {
    fn new(prefix: &str) -> Result<ScratchDir, CoreError> {
        let dir = std::env::temp_dir().join(format!(
            "{prefix}-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&dir)?;
        Ok(ScratchDir(dir))
    }
}

impl Drop for ScratchDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// 인덱스를 HEAD로 씨 뿌린 뒤 `add -A`(빈 인덱스에서 시작하면 지운 파일이 안 잡힌다). `.gitignore` 대상은 빠진다.
pub async fn snapshot_against(dir: &Path, base: &str) -> Result<Snapshot, CoreError> {
    let scratch = ScratchDir::new("ergane-index")?;
    let env = [("GIT_INDEX_FILE", scratch.0.join("index").into_os_string())];
    run(dir, &["read-tree", "HEAD"], &env, READ_LIMIT).await?;
    run(dir, &["add", "-A"], &env, WRITE_LIMIT).await?;
    let stat = run(dir, &["diff", "--cached", "--stat", base], &env, READ_LIMIT).await?;
    let names = run(
        dir,
        &["diff", "--cached", "--name-only", "-z", base],
        &env,
        READ_LIMIT,
    )
    .await?;
    let patch = run_bytes(
        dir,
        &["diff", "--cached", "--binary", "--no-ext-diff", base],
        &env,
        WRITE_LIMIT,
    )
    .await?;
    Ok(Snapshot {
        stat: stat.trim_end().to_owned(),
        patch,
        files: nul_fields(&names).into_iter().map(str::to_owned).collect(),
    })
}

/// 서브 브랜치가 원본에서 갈라진 자리(원본이 앞으로 나갔어도 갈라진 커밋).
pub async fn fork_point(tree: &Path, repo: &Path) -> Result<String, CoreError> {
    let repo_head = run(repo, &["rev-parse", "HEAD"], &[], READ_LIMIT).await?;
    Ok(run(
        tree,
        &["merge-base", "HEAD", repo_head.trim()],
        &[],
        READ_LIMIT,
    )
    .await?
    .trim()
    .to_owned())
}

/// 서브의 변경. 격리 여부는 worktree 폴더가 있는가로 본다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubagentDiff {
    pub isolated: bool,
    /// 격리였을 때의 분기점.
    pub base: Option<String>,
    pub snapshot: Snapshot,
}

pub async fn subagent_diff(repo: &Path, tree: &Path) -> Result<SubagentDiff, CoreError> {
    if tree.is_dir() {
        let base = fork_point(tree, repo).await?;
        let snapshot = snapshot_against(tree, &base).await?;
        return Ok(SubagentDiff {
            isolated: true,
            base: Some(base),
            snapshot,
        });
    }
    Ok(SubagentDiff {
        isolated: false,
        base: None,
        snapshot: snapshot_against(repo, "HEAD").await?,
    })
}

/// 파일 경계에서 자른 패치와 안 실린 파일들.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Truncated {
    pub patch: String,
    pub omitted: Vec<String>,
}

/// 패치가 `limit` 바이트를 넘으면 파일 경계(`diff --git ` 줄)에서 자른다. 반쪽 hunk를 내지 않는다.
pub fn truncate_patch(patch: &str, limit: usize) -> Truncated {
    if patch.len() <= limit {
        return Truncated {
            patch: patch.to_owned(),
            omitted: vec![],
        };
    }
    let mut chunks: Vec<String> = vec![];
    for line in patch.split('\n') {
        match chunks.last_mut() {
            Some(last) if !line.starts_with("diff --git ") => {
                last.push('\n');
                last.push_str(line);
            }
            _ => chunks.push(line.to_owned()),
        }
    }
    let name_re = regex::Regex::new(r"^diff --git a/.* b/(.*)$").expect("regex");
    let (mut kept, mut omitted, mut size) = (vec![], vec![], 0usize);
    for chunk in chunks {
        let bytes = chunk.len() + 1;
        if omitted.is_empty() && size + bytes <= limit {
            size += bytes;
            kept.push(chunk);
            continue;
        }
        let first = chunk.split('\n').next().unwrap_or("");
        omitted.push(
            name_re
                .captures(first)
                .map_or_else(|| "(이름 불명)".to_owned(), |c| c[1].to_owned()),
        );
    }
    Truncated {
        patch: kept.join("\n"),
        omitted,
    }
}

// ─── 머지 ───

/// 얹지 않은 이유.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MergeSkip {
    /// 격리 없이 원본에서 돌았다.
    NotIsolated,
    NoChanges,
    Conflict,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergeResult {
    pub applied: bool,
    /// 얹었거나 얹으려던 파일.
    pub files: Vec<String>,
    /// 걸린 파일. 비었는데 충돌이면 `error`에 git 원문이 있다.
    pub conflicts: Vec<String>,
    pub skipped: Option<MergeSkip>,
    pub error: Option<String>,
}

/// `git apply --check`가 거절한 줄에서 파일 이름을 뽑는다.
pub fn conflict_files(stderr: &str) -> Vec<String> {
    let a = regex::Regex::new(r"^error: patch failed: (.+?):\d+$").expect("regex");
    let b = regex::Regex::new(
        r"^error: (.+?): (?:patch does not apply|already exists|No such file or directory|does not exist in index)",
    )
    .expect("regex");
    let mut found: Vec<String> = vec![];
    for line in stderr.split('\n') {
        // 첫 줄에는 `git apply --check … 실패 — ` 머리가 붙어 있다.
        let line = line.rsplit(" 실패 — ").next().unwrap_or(line).trim();
        if let Some(c) = a.captures(line).or_else(|| b.captures(line)) {
            let f = c[1].to_owned();
            if !found.contains(&f) {
                found.push(f);
            }
        }
    }
    found
}

/// 격리 서브의 변경 전체를 원본 워킹트리에 얹는다. `--check`가 먼저 보고, 통과해야 얹는다(전부 아니면 아무것도).
/// 원본이 더러워도 거절하지 않는다. 커밋하지 않고 이력도 옮기지 않는다.
pub async fn merge(repo: &Path, tree: &Path) -> Result<MergeResult, CoreError> {
    let skip = |s| MergeResult {
        applied: false,
        files: vec![],
        conflicts: vec![],
        skipped: Some(s),
        error: None,
    };
    if !tree.is_dir() {
        return Ok(skip(MergeSkip::NotIsolated));
    }
    let base = fork_point(tree, repo).await?;
    let snap = snapshot_against(tree, &base).await?;
    if snap.files.is_empty() {
        return Ok(skip(MergeSkip::NoChanges));
    }
    let scratch = ScratchDir::new("ergane-patch")?;
    let patch_file = scratch.0.join("merge.patch");
    std::fs::write(&patch_file, &snap.patch)?;
    let patch_arg = path_str(&patch_file);
    // 패치 경로는 저장소 꼭대기 기준이다(워크스페이스가 저장소의 하위 폴더여도).
    let top = PathBuf::from(
        run(repo, &["rev-parse", "--show-toplevel"], &[], READ_LIMIT)
            .await?
            .trim(),
    );
    // git이 돌지 못했거나 시한을 넘긴 것은 충돌이 아니라 실행 오류다(`?`). 거절(0 아닌 종료)만 충돌로 본다.
    let check_args = ["apply", "--check", patch_arg.as_str()];
    let check = run_raw(&top, &check_args, &[], WRITE_LIMIT).await?;
    if !check.status.success() {
        let message = format!(
            "{} 실패 — {}",
            what(&check_args),
            String::from_utf8_lossy(&check.stderr).trim()
        );
        return Ok(MergeResult {
            applied: false,
            files: snap.files,
            conflicts: conflict_files(&message),
            skipped: Some(MergeSkip::Conflict),
            error: Some(message),
        });
    }
    run(&top, &["apply", &patch_arg], &[], WRITE_LIMIT).await?;
    Ok(MergeResult {
        applied: true,
        files: snap.files,
        conflicts: vec![],
        skipped: None,
        error: None,
    })
}

/// `agent merge`의 출력(spec/02 4.12절).
pub fn render_merge(name: &str, r: &MergeResult) -> String {
    match r.skipped {
        Some(MergeSkip::NotIsolated) => {
            return format!(
                "{name}은 격리 없이 원본 폴더에서 돌았다. 그 변경은 이미 원본에 있으므로 얹을 것이 없다."
            );
        }
        Some(MergeSkip::NoChanges) => {
            return format!("{name}이 바꾼 파일이 없다. 얹을 것이 없다.");
        }
        _ => {}
    }
    if r.applied {
        let mut out = vec![
            format!("{name}의 변경 {}개 파일을 원본에 얹었다.", r.files.len()),
            String::new(),
        ];
        out.extend(r.files.iter().map(|f| format!("  {f}")));
        out.push(String::new());
        out.push(
            "커밋하지 않았고 이력도 옮기지 않았다. 서브는 그대로 살아 있다 — 정리는 close가 한다."
                .to_owned(),
        );
        return out.join("\n");
    }
    let head = format!("{name}의 변경을 얹지 못했다. 원본은 전혀 건드리지 않았다.");
    if r.conflicts.is_empty() {
        return [head, String::new(), r.error.clone().unwrap_or_default()].join("\n");
    }
    let mut out = vec![head, String::new(), "걸린 파일:".to_owned()];
    out.extend(r.conflicts.iter().map(|f| format!("  {f}")));
    out.push(String::new());
    out.push(format!(
        "걸린 자리는 이 서브와 원본이 같은 곳을 고친 자리다. 이 서브의 변경 전부는 `agent diff {name}`으로 본다."
    ));
    out.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    fn golden(name: &str) -> Vec<Value> {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/golden/git")
            .join(name);
        serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
    }

    fn strings(v: &Value) -> Vec<String> {
        v.as_array()
            .unwrap()
            .iter()
            .map(|s| s.as_str().unwrap().to_owned())
            .collect()
    }

    // 잡는 결함: 격리 서브 첫 프롬프트의 안내문이 spec/05 4절 문안과 달라지거나(누락 0·1~12·13개 이상 갈래), 12개 경계에서
    // 'showing 12 of N'으로 넘어가는 자리가 하나 어긋난다.
    // 기대값 출처: TS `buildIsolationPreamble` 정답, spec/05 4.3절과 같은 글. 생성기(scripts/golden)는 지웠다(이력 ed5627d).
    // 정답은 동결본이다.
    #[test]
    fn preamble_matches_golden() {
        for c in golden("preamble.json") {
            let got = isolation_preamble(
                Path::new(c["parentPath"].as_str().unwrap()),
                Path::new(c["worktreePath"].as_str().unwrap()),
                &strings(&c["missing"]),
            );
            assert_eq!(got, c["text"].as_str().unwrap());
        }
    }

    // 잡는 결함: 패치를 hunk 가운데서 자르거나(바이트가 아닌 글자 수로 재서 한글 파일에서 어긋남), 안 실린 파일 목록이 빠진다.
    // 기대값 출처: TS `truncatePatch` 정답.
    #[test]
    fn truncate_matches_golden() {
        for c in golden("truncate.json") {
            let got = truncate_patch(
                c["input"].as_str().unwrap(),
                c["limit"].as_u64().unwrap() as usize,
            );
            assert_eq!(
                got.patch,
                c["patch"].as_str().unwrap(),
                "limit {}",
                c["limit"]
            );
            assert_eq!(got.omitted, strings(&c["omitted"]), "limit {}", c["limit"]);
        }
    }

    // 잡는 결함: `agent merge` 출력이 spec/02 4.12절 표(얹음·충돌·변경 없음·격리 아님, 걸린 파일을 못 가리면 git 원문)와 달라진다.
    // 기대값 출처: TS `renderMerge` 정답.
    #[test]
    fn render_merge_matches_golden() {
        for c in golden("merge.json") {
            let r = &c["result"];
            let result = MergeResult {
                applied: r["applied"].as_bool().unwrap(),
                files: strings(&r["files"]),
                conflicts: strings(&r["conflicts"]),
                skipped: match r["reason"].as_str() {
                    Some("not-isolated") => Some(MergeSkip::NotIsolated),
                    Some("no-changes") => Some(MergeSkip::NoChanges),
                    Some(_) => Some(MergeSkip::Conflict),
                    None => None,
                },
                error: r["error"].as_str().map(str::to_owned),
            };
            assert_eq!(
                render_merge("golden-gate", &result),
                c["text"].as_str().unwrap()
            );
        }
    }

    fn sh(dir: &Path, args: &[&str]) {
        let o = std::process::Command::new("git")
            .args(args)
            .current_dir(dir)
            .output()
            .unwrap();
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    }

    // 잡는 결함: 임시 인덱스 패치가 지운 파일(빈 인덱스에서 시작)·바이너리(`--binary` 없음)·파일 모드 변경을 빠뜨리거나
    // 무시 대상을 담아, diff가 실제 변경과 다르고 merge가 원본에 일부만 얹힌다. 패치를 글자로 바꾸며 비UTF-8 텍스트 파일의
    // 바이트가 깨져 merge가 충돌로 거절된다. 한글·공백이 든 경로를 git 인용(`"\355\225\234…"`)째 읽어 diff·머지 영수증·
    // 격리 안내문의 누락 목록에 깨진 이름이 나간다.
    // 기대값 출처: spec/02 4.12절 'agent diff'·'agent merge', spec/05 4절, 배치 4 검토 I8 판정.
    #[tokio::test]
    async fn snapshot_and_merge_carry_deletes_binary_and_mode() {
        let d = tempfile::tempdir().unwrap();
        let repo = d.path().join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        sh(&repo, &["init", "-q", "-b", "main"]);
        for (k, v) in [
            ("user.name", "t"),
            ("user.email", "t@t"),
            ("commit.gpgsign", "false"),
            ("core.autocrlf", "false"),
        ] {
            sh(&repo, &["config", k, v]);
        }
        std::fs::write(repo.join("gone.txt"), "x\n").unwrap();
        std::fs::write(repo.join("run.sh"), "echo\n").unwrap();
        std::fs::write(repo.join(".gitignore"), "skip/\n비밀 메모.txt\n").unwrap();
        std::fs::write(repo.join("비밀 메모.txt"), "x").unwrap();
        // 텍스트로 다뤄지는 비UTF-8 파일(latin-1).
        std::fs::write(repo.join("latin1.txt"), b"caf\xe9\n").unwrap();
        sh(&repo, &["add", "-A"]);
        sh(&repo, &["commit", "-qm", "i"]);
        assert_eq!(list_missing_paths(&repo).await.unwrap(), ["비밀 메모.txt"]);
        let tree = d.path().join("tree");
        add_worktree(&repo, &tree, "t1").await.unwrap();
        std::fs::write(tree.join("새 파일.txt"), "new\n").unwrap();
        std::fs::remove_file(tree.join("gone.txt")).unwrap();
        // 권한만 바뀐 파일.
        let executable = ergane_platform::testing::make_executable(tree.join("run.sh"));
        std::fs::write(tree.join("bin.dat"), [0u8, 159, 146, 150, 0, 1]).unwrap();
        std::fs::write(tree.join("latin1.txt"), b"caf\xe9 cr\xe8me\n").unwrap();
        std::fs::create_dir_all(tree.join("skip")).unwrap();
        std::fs::write(tree.join("skip/x"), "x").unwrap();

        let diff = subagent_diff(&repo, &tree).await.unwrap();
        let mut changed = vec!["bin.dat", "gone.txt", "latin1.txt", "run.sh", "새 파일.txt"];
        changed.retain(|f| executable || *f != "run.sh");
        assert_eq!(diff.snapshot.files, changed);
        assert!(
            diff.snapshot.stat.contains(" 새 파일.txt "),
            "{}",
            diff.snapshot.stat
        );
        let r = merge(&repo, &tree).await.unwrap();
        assert!(r.applied, "{r:?}");
        assert!(render_merge("t1", &r).contains("\n  새 파일.txt\n"));
        assert_eq!(
            std::fs::read_to_string(repo.join("새 파일.txt")).unwrap(),
            "new\n"
        );
        assert!(!repo.join("gone.txt").exists());
        assert_eq!(
            std::fs::read(repo.join("latin1.txt")).unwrap(),
            b"caf\xe9 cr\xe8me\n"
        );
        assert_eq!(
            std::fs::read(repo.join("bin.dat")).unwrap(),
            [0u8, 159, 146, 150, 0, 1]
        );
        if executable {
            let listed = std::process::Command::new("git")
                .args(["diff", "--summary", "--", "run.sh"])
                .current_dir(&repo)
                .output()
                .unwrap();
            let listed = String::from_utf8(listed.stdout).unwrap();
            assert!(listed.contains("100644 => 100755 run.sh"), "{listed}");
        }
        assert!(!repo.join("skip").exists());
        assert!(
            tree.join("gone.txt").symlink_metadata().is_err(),
            "서브 워킹트리는 그대로"
        );
    }

    // 잡는 결함: 충돌 파일을 못 가려 git 원문만 내거나, 오류 첫 줄(`git apply --check … 실패 — ` 머리가 붙은 줄)의 파일을 놓친다.
    // 기대값 출처: git apply --check의 거절 줄 형식(손으로 쓴 값).
    #[test]
    fn conflict_files_include_first_line() {
        let msg = "git apply --check /t/merge.patch 실패 — error: b.txt: already exists in working directory\nerror: patch failed: a.txt:3\nerror: a.txt: patch does not apply";
        assert_eq!(conflict_files(msg), ["b.txt", "a.txt"]);
    }

    // 잡는 결함: 이름을 바꾼 추적 파일의 이전 경로 필드(`status -z`에서 rename 레코드 뒤에 붙는 상태 없는 필드)를 레코드로
    // 읽어, 이전 이름이 `!! `로 시작하면 무시 파일로 안내문 누락 목록에 넣는다.
    // 기대값 출처: git status --porcelain -z 형식(rename은 '새 경로 NUL 이전 경로'), spec/02 4.9절 '`!!` 항목'.
    #[tokio::test]
    async fn missing_paths_skip_rename_source() {
        let d = tempfile::tempdir().unwrap();
        let repo = d.path();
        sh(repo, &["init", "-q", "-b", "main"]);
        for (k, v) in [
            ("user.name", "t"),
            ("user.email", "t@t"),
            ("commit.gpgsign", "false"),
            ("core.autocrlf", "false"),
        ] {
            sh(repo, &["config", k, v]);
        }
        std::fs::write(repo.join(".gitignore"), "skip/\n").unwrap();
        std::fs::create_dir_all(repo.join("skip")).unwrap();
        std::fs::write(repo.join("skip/x"), "x").unwrap();
        std::fs::write(repo.join("!! old.txt"), "same\n").unwrap();
        sh(repo, &["add", "-A"]);
        sh(repo, &["commit", "-qm", "i"]);
        sh(repo, &["mv", "!! old.txt", "new.txt"]);
        assert_eq!(list_missing_paths(repo).await.unwrap(), ["skip/"]);
    }
}
