//! git 모듈 시험. 임시 레포와 로컬 bare 원격만 쓴다(네트워크·사용자 레포 없음).

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, mpsc};
use std::time::Duration;

use tempfile::TempDir;

use crate::compare::Read;
use crate::error::AppResult;

use super::history;
use super::ops::{self, Mode};
use super::repo::{self, Repo};
use super::status::{self, parse_ignored, parse_numstat, parse_status};
use super::versions;
use super::watch::{self, Sinks};
use super::{Git, WatchItem};
use crate::watcher::Hub;

#[cfg(unix)]
use std::os::unix::fs::symlink;
/// Windows는 파일 링크와 폴더 링크가 따로다.
#[cfg(windows)]
fn symlink(to: impl AsRef<Path>, link: impl AsRef<Path>) -> std::io::Result<()> {
    let (to, link) = (to.as_ref(), link.as_ref());
    if link.parent().unwrap().join(to).is_dir() {
        std::os::windows::fs::symlink_dir(to, link)
    } else {
        std::os::windows::fs::symlink_file(to, link)
    }
}

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .current_dir(dir)
        .args(args)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@example.com")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@example.com")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn write(dir: &Path, rel: &str, content: &str) {
    let p = dir.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, content).unwrap();
}

/// 커밋 하나(a.txt)가 있는 저장소.
fn fresh() -> TempDir {
    let d = tempfile::tempdir().unwrap();
    git(d.path(), &["init", "-q", "-b", "main"]);
    git(d.path(), &["config", "pull.rebase", "false"]);
    write(d.path(), "a.txt", "one\n");
    git(d.path(), &["add", "-A"]);
    git(d.path(), &["commit", "-q", "-m", "first"]);
    d
}

/// `fresh()`에 로컬 bare 원격 `origin`을 달고 main을 올린 저장소와 원격 폴더.
fn with_remote() -> (TempDir, TempDir) {
    let d = fresh();
    let remote = tempfile::tempdir().unwrap();
    git(remote.path(), &["init", "-q", "--bare", "-b", "main"]);
    git(
        d.path(),
        &["remote", "add", "origin", remote.path().to_str().unwrap()],
    );
    git(d.path(), &["push", "-q", "-u", "origin", "main"]);
    (d, remote)
}

async fn open(d: &Path) -> Repo {
    repo::open(d.to_str().unwrap()).await.unwrap()
}

fn names(list: &[status::Change]) -> Vec<(String, String)> {
    list.iter()
        .map(|c| (c.path.clone(), c.status.clone()))
        .collect()
}

// 잡는 결함: 파일 패널의 뿌리가 저장소 하위 폴더(또는 그 폴더를 가리키는 링크)인데 저장소 맨 위와 글자가 닿지 않아 git 표시가 엉뚱한
// 경로에 붙는다. 상태는 읽은 폴더의 저장소 안 위치(접두사)를 실제 위치로 함께 준다.
#[tokio::test]
async fn status_reports_where_the_opened_folder_sits_inside_the_repo_even_through_a_link() {
    let d = fresh();
    write(d.path(), "pkg/src/b.txt", "x\n");
    let at = |p: &Path| p.to_path_buf();
    assert_eq!(open(&at(d.path())).await.prefix, "");
    assert_eq!(open(&d.path().join("pkg")).await.prefix, "pkg/");
    assert_eq!(open(&d.path().join("pkg/src")).await.prefix, "pkg/src/");
    let links = tempfile::tempdir().unwrap();
    let link = links.path().join("shortcut");
    symlink(d.path().join("pkg"), &link).unwrap();
    let repo = open(&link).await;
    assert_eq!(repo.prefix, "pkg/");
    assert_eq!(status::read(&repo).await.unwrap().prefix, "pkg/");
}

// ─── 상태 파싱 ───

#[test]
fn status_parse_splits_staged_from_unstaged_and_reads_branch_header() {
    let raw = b"# branch.oid abc123\0# branch.head develop\0# branch.upstream origin/develop\0# branch.ab +2 -1\0\
1 M. N... 100644 100644 100644 h1 h2 s.rs\0\
1 .M N... 100644 100644 100644 h1 h2 u.rs\0\
1 MM N... 100644 100644 100644 h1 h2 both.rs\0\
2 R. N... 100644 100644 100644 h1 h2 R100 new name.rs\0old name.rs\0\
u UU N... 100644 100644 100644 100644 h1 h2 h3 clash.rs\0\
? new file.txt\0! target/\0! .env\0";
    let (b, staged, changes, conflicts) = parse_status(raw);
    // 무시 줄(`--ignored=matching`)은 변경 묶음에 섞이지 않고 따로 읽힌다. 폴더는 `/`를 지닌다.
    assert_eq!(parse_ignored(raw), ["target/", ".env"]);
    assert_eq!(b.head.as_deref(), Some("develop"));
    assert_eq!(b.upstream.as_deref(), Some("origin/develop"));
    assert_eq!((b.ahead, b.behind), (2, 1));
    assert_eq!(
        names(&staged),
        [
            ("both.rs".into(), "M".into()),
            ("new name.rs".into(), "R".into()),
            ("s.rs".into(), "M".into())
        ]
    );
    assert_eq!(staged[1].orig_path.as_deref(), Some("old name.rs"));
    assert_eq!(
        names(&changes),
        [
            ("both.rs".into(), "M".into()),
            ("clash.rs".into(), "!".into()),
            ("new file.txt".into(), "U".into()),
            ("u.rs".into(), "M".into())
        ]
    );
    assert_eq!(conflicts, 1);
}

#[test]
fn status_parse_marks_unborn_branch_and_detached_head() {
    let (b, ..) = parse_status(b"# branch.oid (initial)\0# branch.head main\0");
    assert_eq!((b.oid, b.head.as_deref()), (None, Some("main")));
    let (b, ..) = parse_status(b"# branch.oid abc\0# branch.head (detached)\0");
    assert_eq!(b.head, None);
}

#[test]
fn numstat_parse_reads_binary_and_rename_lines() {
    let raw = b"3\t1\ta.rs\0-\t-\timg.png\x005\t0\t\0old.rs\0new.rs\0";
    let m = parse_numstat(raw);
    assert_eq!(m["a.rs"], (Some(3), Some(1)));
    assert_eq!(m["img.png"], (None, None));
    assert_eq!(m["new.rs"], (Some(5), Some(0)));
}

#[tokio::test]
async fn status_of_real_repo_separates_staged_changes_and_counts_lines() {
    let d = fresh();
    write(d.path(), "a.txt", "one\ntwo\n");
    write(d.path(), "b.txt", "x\ny\nz\n");
    git(d.path(), &["add", "b.txt"]);
    write(d.path(), "c dir/new.txt", "n1\nn2");
    let s = status::read(&open(d.path()).await).await.unwrap();
    assert_eq!(names(&s.staged), [("b.txt".into(), "A".into())]);
    assert_eq!(s.staged[0].added, Some(3));
    assert_eq!(
        names(&s.changes),
        [
            ("a.txt".into(), "M".into()),
            ("c dir/new.txt".into(), "U".into())
        ]
    );
    assert_eq!(
        (s.changes[0].added, s.changes[0].deleted),
        (Some(1), Some(0))
    );
    assert_eq!(s.changes[1].added, Some(2));
    assert_eq!(s.branch.head.as_deref(), Some("main"));
    assert_eq!(s.operation, None);
}

#[tokio::test]
async fn status_reports_merge_conflict_as_operation_and_conflict_entry() {
    let d = fresh();
    git(d.path(), &["switch", "-q", "-c", "side"]);
    write(d.path(), "a.txt", "side\n");
    git(d.path(), &["commit", "-q", "-am", "side"]);
    git(d.path(), &["switch", "-q", "main"]);
    write(d.path(), "a.txt", "main\n");
    git(d.path(), &["commit", "-q", "-am", "main"]);
    let r = Command::new("git")
        .current_dir(d.path())
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args(["merge", "side"])
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .output()
        .unwrap();
    assert!(!r.status.success());
    let s = status::read(&open(d.path()).await).await.unwrap();
    assert_eq!(s.operation.as_deref(), Some("merge"));
    assert_eq!(s.conflicts, 1);
    assert_eq!(names(&s.changes), [("a.txt".into(), "!".into())]);
}

// 잡는 결함: 하위 폴더나 링크 경로로 물으면 작업 트리 맨 위가 아니라 물은 경로를 돌려줘, 같은 작업 트리의 폴더가 서로 다른 것으로
// 가려진다(브랜치 옮기기 판정이 하위 폴더 세션을 놓친다). 저장소가 아니면 오류여야 한다 — 빈 값·원래 경로로 때우지 않는다.
#[tokio::test]
async fn toplevel_resolves_subfolders_and_links_to_the_real_top_and_fails_outside_a_repo() {
    let d = fresh();
    write(d.path(), "pkg/deep/x.txt", "x\n");
    let top = ergane_platform::path::real(d.path()).unwrap();
    let sub = d.path().join("pkg/deep");
    let got = super::git_toplevel(sub.to_str().unwrap().into())
        .await
        .unwrap();
    assert_eq!(ergane_platform::path::real(Path::new(&got)).unwrap(), top);
    assert_eq!(PathBuf::from(&got), top, "링크가 풀린 실제 경로여야 한다");

    let links = tempfile::tempdir().unwrap();
    let link = links.path().join("to-repo");
    symlink(d.path(), &link).unwrap();
    let got = super::git_toplevel(link.join("pkg").to_str().unwrap().into())
        .await
        .unwrap();
    assert_eq!(PathBuf::from(got), top);

    let plain = tempfile::tempdir().unwrap();
    assert!(
        super::git_toplevel(plain.path().to_str().unwrap().into())
            .await
            .is_err()
    );
}

#[tokio::test]
async fn open_rejects_non_repo_and_relative_path() {
    let d = tempfile::tempdir().unwrap();
    let e = repo::open(d.path().to_str().unwrap()).await.unwrap_err();
    assert_eq!(e.kind, "invalid");
    assert_eq!(e.data.unwrap()["reason"], "not-a-repo");
    assert_eq!(
        repo::open("relative/dir").await.unwrap_err().kind,
        "invalid"
    );
    assert_eq!(
        repo::open(d.path().join("none").to_str().unwrap())
            .await
            .unwrap_err()
            .kind,
        "not-found"
    );
}

// ─── 스테이징 ───

#[tokio::test]
async fn stage_and_unstage_one_file_or_all_even_before_first_commit() {
    let d = tempfile::tempdir().unwrap();
    git(d.path(), &["init", "-q", "-b", "main"]);
    write(d.path(), "a.txt", "a\n");
    write(d.path(), "b.txt", "b\n");
    let r = open(d.path()).await;
    ops::stage(&r, Some(&["a.txt".to_string()])).await.unwrap();
    let s = status::read(&r).await.unwrap();
    assert_eq!(names(&s.staged), [("a.txt".into(), "A".into())]);
    ops::stage(&r, None).await.unwrap();
    assert_eq!(status::read(&r).await.unwrap().staged.len(), 2);
    ops::unstage(&r, Some(&["a.txt".to_string()]))
        .await
        .unwrap();
    assert_eq!(
        names(&status::read(&r).await.unwrap().staged),
        [("b.txt".into(), "A".into())]
    );
    ops::unstage(&r, None).await.unwrap();
    assert!(status::read(&r).await.unwrap().staged.is_empty());
}

// `*`가 든 이름은 Windows에서 만들 수 없다.
#[cfg(unix)]
#[tokio::test]
async fn stage_takes_names_literally_and_refuses_paths_outside_the_repo() {
    let d = fresh();
    write(d.path(), "*.rs", "star\n");
    write(d.path(), "x.rs", "x\n");
    let r = open(d.path()).await;
    ops::stage(&r, Some(&["*.rs".to_string()])).await.unwrap();
    assert_eq!(
        names(&status::read(&r).await.unwrap().staged),
        [("*.rs".into(), "A".into())]
    );
    let e = ops::stage(&r, Some(&["../x".to_string()]))
        .await
        .unwrap_err();
    assert_eq!(e.kind, "outside-root");
}

#[tokio::test]
async fn staging_a_deleted_file_stages_the_deletion() {
    let d = fresh();
    std::fs::remove_file(d.path().join("a.txt")).unwrap();
    let r = open(d.path()).await;
    ops::stage(&r, Some(&["a.txt".to_string()])).await.unwrap();
    assert_eq!(
        names(&status::read(&r).await.unwrap().staged),
        [("a.txt".into(), "D".into())]
    );
}

// ─── 커밋 다섯 방식 ───

#[tokio::test]
async fn commit_takes_only_staged_changes_and_leaves_the_rest() {
    let d = fresh();
    write(d.path(), "a.txt", "changed\n");
    write(d.path(), "b.txt", "new\n");
    git(d.path(), &["add", "b.txt"]);
    let r = open(d.path()).await;
    ops::commit(&r, "add b", Mode::Commit).await.unwrap();
    assert_eq!(
        git(d.path(), &["show", "--name-only", "--format=%s", "HEAD"]),
        "add b\n\nb.txt"
    );
    let s = status::read(&r).await.unwrap();
    assert!(s.staged.is_empty());
    assert_eq!(names(&s.changes), [("a.txt".into(), "M".into())]);
}

#[tokio::test]
async fn commit_refuses_when_nothing_is_staged_or_message_is_empty() {
    let d = fresh();
    write(d.path(), "a.txt", "changed\n");
    let r = open(d.path()).await;
    let e = ops::commit(&r, "msg", Mode::Commit).await.unwrap_err();
    assert_eq!(e.data.unwrap()["reason"], "nothing-staged");
    git(d.path(), &["add", "-A"]);
    let e = ops::commit(&r, "  \n", Mode::Commit).await.unwrap_err();
    assert_eq!(e.data.unwrap()["reason"], "empty-message");
    assert_eq!(git(d.path(), &["log", "--format=%s"]), "first");
}

#[tokio::test]
async fn commit_message_with_leading_dash_and_multiple_lines_is_kept_verbatim() {
    let d = fresh();
    write(d.path(), "b.txt", "b\n");
    git(d.path(), &["add", "-A"]);
    ops::commit(&open(d.path()).await, "-n title\n\nbody line", Mode::Commit)
        .await
        .unwrap();
    assert_eq!(
        git(d.path(), &["log", "-1", "--format=%B"]),
        "-n title\n\nbody line"
    );
}

#[tokio::test]
async fn commit_and_push_publishes_to_origin() {
    let (d, remote) = with_remote();
    write(d.path(), "b.txt", "b\n");
    git(d.path(), &["add", "-A"]);
    ops::commit(&open(d.path()).await, "to remote", Mode::CommitPush)
        .await
        .unwrap();
    assert_eq!(
        git(remote.path(), &["log", "-1", "--format=%s", "main"]),
        "to remote"
    );
}

#[tokio::test]
async fn commit_and_push_on_branch_without_upstream_sets_upstream_to_origin() {
    let (d, remote) = with_remote();
    git(d.path(), &["switch", "-q", "-c", "topic"]);
    write(d.path(), "b.txt", "b\n");
    git(d.path(), &["add", "-A"]);
    ops::commit(&open(d.path()).await, "topic work", Mode::CommitPush)
        .await
        .unwrap();
    assert_eq!(
        git(remote.path(), &["log", "-1", "--format=%s", "topic"]),
        "topic work"
    );
    assert_eq!(
        git(d.path(), &["rev-parse", "--abbrev-ref", "topic@{u}"]),
        "origin/topic"
    );
}

#[tokio::test]
async fn commit_and_sync_pulls_remote_work_before_pushing() {
    let (d, remote) = with_remote();
    // 다른 사본이 원격에 커밋을 올린다.
    let other = tempfile::tempdir().unwrap();
    git(
        other.path(),
        &["clone", "-q", remote.path().to_str().unwrap(), "."],
    );
    write(other.path(), "theirs.txt", "t\n");
    git(other.path(), &["add", "-A"]);
    git(other.path(), &["commit", "-q", "-m", "theirs"]);
    git(other.path(), &["push", "-q", "origin", "main"]);
    write(d.path(), "mine.txt", "m\n");
    git(d.path(), &["add", "-A"]);
    ops::commit(&open(d.path()).await, "mine", Mode::CommitSync)
        .await
        .unwrap();
    assert!(d.path().join("theirs.txt").exists());
    let subjects = git(remote.path(), &["log", "--format=%s", "main"]);
    assert!(
        subjects.contains("mine") && subjects.contains("theirs"),
        "{subjects}"
    );
}

#[tokio::test]
async fn commit_and_sync_failure_in_push_step_says_commit_succeeded() {
    let d = fresh(); // 원격이 없다
    write(d.path(), "b.txt", "b\n");
    git(d.path(), &["add", "-A"]);
    let e = ops::commit(&open(d.path()).await, "local only", Mode::CommitSync)
        .await
        .unwrap_err();
    let data = e.data.unwrap();
    assert_eq!(
        (data["step"].as_str(), data["committed"].as_bool()),
        (Some("push"), Some(true))
    );
    assert_eq!(git(d.path(), &["log", "-1", "--format=%s"]), "local only");
}

#[tokio::test]
async fn amend_rewrites_last_commit_and_empty_message_keeps_old_one() {
    let d = fresh();
    let r = open(d.path()).await;
    write(d.path(), "b.txt", "b\n");
    git(d.path(), &["add", "-A"]);
    ops::commit(&r, "keep this", Mode::Amend).await.unwrap();
    assert_eq!(git(d.path(), &["log", "--format=%s"]), "keep this");
    write(d.path(), "c.txt", "c\n");
    git(d.path(), &["add", "-A"]);
    ops::commit(&r, "", Mode::Amend).await.unwrap();
    assert_eq!(git(d.path(), &["log", "--format=%s"]), "keep this");
    assert_eq!(
        git(d.path(), &["show", "--name-only", "--format=", "HEAD"])
            .lines()
            .count(),
        3
    );
    write(d.path(), "d.txt", "d\n");
    git(d.path(), &["add", "-A"]);
    ops::commit(&r, "new words", Mode::Amend).await.unwrap();
    assert_eq!(git(d.path(), &["log", "--format=%s"]), "new words");
}

#[tokio::test]
async fn amend_and_push_pushes_the_rewritten_unpublished_commit() {
    let (d, remote) = with_remote();
    write(d.path(), "b.txt", "b\n");
    git(d.path(), &["add", "-A"]);
    let r = open(d.path()).await;
    ops::commit(&r, "draft", Mode::Commit).await.unwrap();
    write(d.path(), "c.txt", "c\n");
    git(d.path(), &["add", "-A"]);
    // 원격에는 'draft'가 없으므로 고쳐 쓴 커밋이 그냥 올라간다.
    ops::commit(&r, "final", Mode::AmendPush).await.unwrap();
    assert_eq!(
        git(remote.path(), &["log", "-1", "--format=%s", "main"]),
        "final"
    );
}

#[tokio::test]
async fn failing_pre_commit_hook_is_reported_with_its_message_and_no_commit_made() {
    let d = fresh();
    let hook = d.path().join(".git/hooks/pre-commit");
    std::fs::write(&hook, "#!/bin/sh\necho 'lint failed' >&2\nexit 1\n").unwrap();
    #[cfg(unix)]
    std::fs::set_permissions(&hook, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    write(d.path(), "b.txt", "b\n");
    git(d.path(), &["add", "-A"]);
    let e = ops::commit(&open(d.path()).await, "x", Mode::Commit)
        .await
        .unwrap_err();
    assert!(e.message.contains("lint failed"), "{}", e.message);
    assert_eq!(e.data.unwrap()["step"], "commit");
    assert_eq!(git(d.path(), &["log", "--format=%s"]), "first");
}

// ─── 그래프와 커밋별 파일 ───

// 잡는 결함: 표지를 지금 브랜치 · 그 원격 짝 · 다른 지역 · 다른 원격으로 가르지 못하거나(원격 브랜치를 모두 원격 짝의 보라로),
// 태그 · `origin/HEAD`까지 표지로 달거나, 지금 브랜치가 다른 표지 뒤로 밀려 이름이 아이콘으로만 보인다(spec/02 6.6).
// 분리된 HEAD는 `HEAD`를 지금 표지로 단다.
#[test]
fn log_parse_marks_current_other_local_and_remote_branches_only() {
    let rec = |sha: &str, parents: &str, decor: &str, subj: &str| {
        format!("{sha}\x1f{parents}\x1f{}\x1f{decor}\x1f{subj}\0", &sha[..3])
    };
    let refs = |c: &history::Commit| {
        c.refs
            .iter()
            .map(|r| (r.name.clone(), r.kind.clone()))
            .collect::<Vec<_>>()
    };
    let pair = |n: &str, k: &str| (n.to_string(), k.to_string());
    let raw = format!(
        "{}{}{}",
        rec(
            "aaa111",
            "bbb222 ccc333",
            "refs/heads/feature/x, HEAD -> refs/heads/develop, tag: refs/tags/v1",
            "merge"
        ),
        rec(
            "bbb222",
            "ddd444",
            "refs/remotes/origin/other, refs/remotes/origin/HEAD, refs/heads/other, refs/remotes/origin/develop",
            "second"
        ),
        rec("ccc333", "", "", "root")
    );
    let c = history::parse_log(raw.as_bytes(), Some("develop"), Some("origin/develop"));
    assert_eq!(c.len(), 3);
    assert_eq!(c[0].parents, ["bbb222", "ccc333"]);
    assert_eq!(
        refs(&c[0]),
        [pair("develop", "head"), pair("feature/x", "local")]
    );
    assert_eq!(
        refs(&c[1]),
        [
            pair("origin/develop", "upstream"),
            pair("other", "local"),
            pair("origin/other", "remote")
        ]
    );
    assert!(c[2].refs.is_empty());
    let detached = rec("eee555", "", "HEAD, refs/heads/main", "x");
    assert_eq!(
        refs(&history::parse_log(detached.as_bytes(), None, None)[0]),
        [pair("HEAD", "head"), pair("main", "local")]
    );
}

#[tokio::test]
async fn graph_lists_merge_parents_pages_by_limit_and_marks_head_and_upstream() {
    let (d, _remote) = with_remote();
    git(d.path(), &["switch", "-q", "-c", "side"]);
    write(d.path(), "s.txt", "s\n");
    git(d.path(), &["add", "-A"]);
    git(d.path(), &["commit", "-q", "-m", "side work"]);
    git(d.path(), &["switch", "-q", "main"]);
    write(d.path(), "m.txt", "m\n");
    git(d.path(), &["add", "-A"]);
    git(d.path(), &["commit", "-q", "-m", "main work"]);
    git(
        d.path(),
        &["merge", "-q", "--no-ff", "-m", "merge side", "side"],
    );
    let r = open(d.path()).await;
    let g = history::graph(&r, 0, 2).await.unwrap();
    assert_eq!(g.commits.len(), 2);
    assert!(g.has_more);
    assert_eq!(g.commits[0].subject, "merge side");
    assert_eq!(g.commits[0].parents.len(), 2);
    assert_eq!(g.commits[0].refs[0].kind, "head");
    let rest = history::graph(&r, 2, 10).await.unwrap();
    assert!(!rest.has_more);
    let all: Vec<&str> = g
        .commits
        .iter()
        .chain(&rest.commits)
        .map(|c| c.subject.as_str())
        .collect();
    assert_eq!(all.len(), 4);
    assert!(all.contains(&"first") && all.contains(&"side work"));
    let first = rest.commits.iter().find(|c| c.subject == "first").unwrap();
    assert!(
        first
            .refs
            .iter()
            .any(|r| r.name == "origin/main" && r.kind == "upstream")
    );
}

// 잡는 결함: 그래프가 지금 브랜치와 그 상류만 읽어, 합치지 않은 다른 지역 브랜치와 다른 원격 브랜치의 커밋이 안 보인다
// (spec/02 6.6 '지역 · 원격 브랜치 전부').
#[tokio::test]
async fn graph_reads_branches_not_reachable_from_head() {
    let (d, _remote) = with_remote();
    for branch in ["lonely", "pushed"] {
        git(d.path(), &["switch", "-q", "-c", branch, "main"]);
        write(d.path(), &format!("{branch}.txt"), "x\n");
        git(d.path(), &["add", "-A"]);
        git(d.path(), &["commit", "-q", "-m", &format!("{branch} work")]);
    }
    git(d.path(), &["push", "-q", "origin", "pushed"]);
    git(d.path(), &["switch", "-q", "main"]);
    git(d.path(), &["branch", "-q", "-D", "pushed"]);
    let g = history::graph(&open(d.path()).await, 0, 10).await.unwrap();
    let marked = |subject: &str| {
        let c = g.commits.iter().find(|c| c.subject == subject).unwrap();
        c.refs
            .iter()
            .map(|r| (r.name.as_str(), r.kind.as_str()))
            .collect::<Vec<_>>()
    };
    assert_eq!(marked("lonely work"), [("lonely", "local")]);
    assert_eq!(marked("pushed work"), [("origin/pushed", "remote")]);
}

#[tokio::test]
async fn graph_of_repo_without_commits_is_empty() {
    let d = tempfile::tempdir().unwrap();
    git(d.path(), &["init", "-q", "-b", "main"]);
    let g = history::graph(&open(d.path()).await, 0, 10).await.unwrap();
    assert!(g.commits.is_empty() && !g.has_more);
}

#[tokio::test]
async fn commit_files_compare_with_first_parent_and_follow_renames() {
    let d = fresh();
    let root_sha = git(d.path(), &["rev-parse", "HEAD"]);
    git(d.path(), &["mv", "a.txt", "dir_a.txt"]);
    write(d.path(), "b.txt", "b1\nb2\n");
    git(d.path(), &["add", "-A"]);
    git(d.path(), &["commit", "-q", "-m", "rename and add"]);
    let r = open(d.path()).await;
    let head = git(d.path(), &["rev-parse", "HEAD"]);
    let files = history::commit_files(&r, &head).await.unwrap();
    assert_eq!(
        names(&files),
        [
            ("b.txt".into(), "A".into()),
            ("dir_a.txt".into(), "R".into())
        ]
    );
    assert_eq!(files[0].added, Some(2));
    assert_eq!(files[1].orig_path.as_deref(), Some("a.txt"));
    // 루트 커밋은 빈 트리 대비다.
    let root_files = history::commit_files(&r, &root_sha).await.unwrap();
    assert_eq!(names(&root_files), [("a.txt".into(), "A".into())]);
    assert!(history::commit_files(&r, "--all").await.is_err());
}

#[tokio::test]
async fn commit_files_of_a_merge_commit_show_what_the_merge_brought_in() {
    let d = fresh();
    git(d.path(), &["switch", "-q", "-c", "side"]);
    write(d.path(), "s.txt", "s\n");
    git(d.path(), &["add", "-A"]);
    git(d.path(), &["commit", "-q", "-m", "side"]);
    git(d.path(), &["switch", "-q", "main"]);
    write(d.path(), "m.txt", "m\n");
    git(d.path(), &["add", "-A"]);
    git(d.path(), &["commit", "-q", "-m", "main"]);
    git(d.path(), &["merge", "-q", "--no-ff", "-m", "merge", "side"]);
    let head = git(d.path(), &["rev-parse", "HEAD"]);
    let files = history::commit_files(&open(d.path()).await, &head)
        .await
        .unwrap();
    assert_eq!(names(&files), [("s.txt".into(), "A".into())]);
}

// ─── diff 탭의 두 쪽 ───

async fn read_versions(
    repo: &Repo,
    path: &str,
    source: &str,
    sha: Option<&str>,
    force: bool,
) -> AppResult<Read> {
    versions::file_versions(repo, path, source, sha, force, None)
        .await
        .map(Read::from)
}

#[tokio::test]
async fn versions_worktree_compares_index_with_working_file() {
    let d = fresh();
    write(d.path(), "a.txt", "staged\n");
    git(d.path(), &["add", "a.txt"]);
    write(d.path(), "a.txt", "working\n");
    let r = open(d.path()).await;
    let v = read_versions(&r, "a.txt", "worktree", None, false)
        .await
        .unwrap();
    assert_eq!(
        (v.old.as_deref(), v.new.as_deref()),
        (Some("staged\n"), Some("working\n"))
    );
    assert_eq!(v.root, r.top.to_string_lossy());
    // 추적하지 않는 새 파일은 옛 쪽이 없다. 지운 파일은 새 쪽이 없다.
    write(d.path(), "n.txt", "n\n");
    let v = read_versions(&r, "n.txt", "worktree", None, false)
        .await
        .unwrap();
    assert_eq!((v.old, v.new.as_deref()), (None, Some("n\n")));
    std::fs::remove_file(d.path().join("a.txt")).unwrap();
    let v = read_versions(&r, "a.txt", "worktree", None, false)
        .await
        .unwrap();
    assert_eq!((v.old.as_deref(), v.new), (Some("staged\n"), None));
}

#[tokio::test]
async fn versions_staged_compares_head_with_index_including_rename_and_new_file() {
    let d = fresh();
    let body = "line 1\nline 2\nline 3\nline 4\nline 5\nline 6\n";
    write(d.path(), "a.txt", body);
    git(d.path(), &["commit", "-q", "-am", "longer"]);
    git(d.path(), &["mv", "a.txt", "b.txt"]);
    write(d.path(), "b.txt", &format!("{body}more\n"));
    git(d.path(), &["add", "b.txt"]);
    write(d.path(), "c.txt", "c\n");
    git(d.path(), &["add", "c.txt"]);
    let r = open(d.path()).await;
    let v = read_versions(&r, "b.txt", "staged", None, false)
        .await
        .unwrap();
    assert_eq!(
        (v.old.as_deref(), v.new.as_deref()),
        (Some(body), Some(format!("{body}more\n").as_str()))
    );
    let v = read_versions(&r, "c.txt", "staged", None, false)
        .await
        .unwrap();
    assert_eq!((v.old, v.new.as_deref()), (None, Some("c\n")));
}

#[tokio::test]
async fn versions_commit_compares_parent_with_commit_and_root_commit_has_no_old() {
    let d = fresh();
    let first = git(d.path(), &["rev-parse", "HEAD"]);
    write(d.path(), "a.txt", "two\n");
    git(d.path(), &["commit", "-q", "-am", "edit"]);
    git(d.path(), &["mv", "a.txt", "z.txt"]);
    git(d.path(), &["commit", "-q", "-m", "mv"]);
    let r = open(d.path()).await;
    let second = git(d.path(), &["rev-parse", "HEAD~1"]);
    let third = git(d.path(), &["rev-parse", "HEAD"]);
    let v = read_versions(&r, "a.txt", "commit", Some(&second), false)
        .await
        .unwrap();
    assert_eq!(
        (v.old.as_deref(), v.new.as_deref()),
        (Some("one\n"), Some("two\n"))
    );
    let v = read_versions(&r, "z.txt", "commit", Some(&third), false)
        .await
        .unwrap();
    assert_eq!(
        (v.old.as_deref(), v.new.as_deref()),
        (Some("two\n"), Some("two\n"))
    );
    let v = read_versions(&r, "a.txt", "commit", Some(&first), false)
        .await
        .unwrap();
    assert_eq!((v.old, v.new.as_deref()), (None, Some("one\n")));
}

#[tokio::test]
async fn versions_flag_binary_and_too_large_files_with_null_sides() {
    let d = fresh();
    std::fs::write(d.path().join("bin.dat"), [0u8, 1, 2, 3]).unwrap();
    // 이진 파일인지는 크기를 묻기 전에 앞부분으로 안다.
    let large = |name: &str, head: &str| {
        write(d.path(), name, head);
        let f = std::fs::File::options()
            .write(true)
            .open(d.path().join(name))
            .unwrap();
        f.set_len(crate::fs::MAX_READ_BYTES + 1).unwrap();
    };
    large("big.txt", &"a\n".repeat(4000));
    large("big.dat", "\0");
    let r = open(d.path()).await;
    let v = read_versions(&r, "bin.dat", "worktree", None, false)
        .await
        .unwrap();
    assert!(v.binary && !v.too_large && v.old.is_none() && v.new.is_none());
    let v = read_versions(&r, "big.txt", "worktree", None, false)
        .await
        .unwrap();
    assert!(v.too_large && !v.binary && v.old.is_none() && v.new.is_none());
    let v = read_versions(&r, "big.dat", "worktree", None, false)
        .await
        .unwrap();
    assert!(v.binary && !v.too_large);
    // 이진이 커밋돼 있어도 같다.
    git(d.path(), &["add", "bin.dat"]);
    let v = read_versions(&r, "bin.dat", "staged", None, false)
        .await
        .unwrap();
    assert!(v.binary);
}

// 잡는 결함: 메모리에 올리지 않는 큰 내용이 임시 파일로 오가며 빠지거나 바뀐다. 바뀐 자리의 글이 답에 다 실리지 않을 때 화면이 글을 물어 갈
// 길이 없다. 파일이 그대로인데 창 초점이 돌아올 때마다 큰 파일을 다시 견준다.
#[tokio::test(flavor = "multi_thread")]
async fn a_diff_too_big_for_memory_is_compared_from_disk_and_read_on_demand() {
    let d = fresh();
    let line = |i: usize| format!("{i} {}\n", "가".repeat(100));
    let n = crate::compare::IN_MEMORY as usize / line(0).len() + 1000;
    let text: String = (0..n).map(line).collect();
    write(d.path(), "log.txt", &text);
    git(d.path(), &["add", "log.txt"]);
    write(
        d.path(),
        "log.txt",
        &format!("{}{text}end", "new\n".repeat(600_000)),
    );
    let client = Git::default();
    let run = |command: &'static str, params: serde_json::Value| {
        let client = client.clone();
        async move {
            super::run(
                &client,
                command,
                crate::service::Args::from(params),
                || unreachable!(),
            )
            .await
        }
    };
    let cwd = d.path().to_str().unwrap();
    let mut args = serde_json::json!({ "cwd": cwd, "path": "log.txt", "source": "worktree" });
    let v = run("git_diff_open", args.clone()).await.unwrap();
    assert_eq!(v["changes"], format!("0 0 600000 {n} 0 1 "));
    assert!(v["texts"].is_null());
    let ask = serde_json::json!({ "id": v["id"], "side": "new", "from": 600_000 + n, "count": 9 });
    let lines = run("git_diff_lines", ask.clone()).await.unwrap();
    assert_eq!(lines, serde_json::json!([line(n - 1).trim_end(), "end"]));
    args["known"] = v["stamp"].clone();
    assert_eq!(run("git_diff_open", args).await.unwrap()["unchanged"], true);
    run("git_diff_close", serde_json::json!({ "id": v["id"] }))
        .await
        .unwrap();
    assert!(run("git_diff_lines", ask).await.is_err());
}

#[tokio::test]
async fn versions_refuse_escaping_paths_and_unknown_source() {
    let d = fresh();
    let r = open(d.path()).await;
    for bad in ["../etc/passwd", "/etc/passwd", "a/../../x", ""] {
        let e = read_versions(&r, bad, "worktree", None, false)
            .await
            .unwrap_err();
        assert_eq!(e.kind, "outside-root", "{bad}");
    }
    assert_eq!(
        read_versions(&r, "a.txt", "nope", None, false)
            .await
            .unwrap_err()
            .kind,
        "invalid"
    );
    assert_eq!(
        read_versions(&r, "a.txt", "commit", None, false)
            .await
            .unwrap_err()
            .kind,
        "invalid"
    );
    assert_eq!(
        read_versions(&r, "a.txt", "commit", Some("-x"), false)
            .await
            .unwrap_err()
            .kind,
        "invalid"
    );
}

// ─── 브랜치 ───

#[tokio::test]
async fn branches_list_local_remote_and_worktree_owner() {
    let (d, _remote) = with_remote();
    git(d.path(), &["branch", "feature"]);
    let tree = tempfile::tempdir().unwrap();
    let wt: PathBuf = tree.path().join("wt");
    git(
        d.path(),
        &[
            "worktree",
            "add",
            "-q",
            wt.to_str().unwrap(),
            "-b",
            "elsewhere",
        ],
    );
    let b = ops::branches(&open(d.path()).await).await.unwrap();
    assert_eq!(b.current.as_deref(), Some("main"));
    let name = |x: &str| b.local.iter().find(|l| l.name == x).unwrap();
    assert_eq!(name("main").upstream.as_deref(), Some("origin/main"));
    assert_eq!(name("main").worktree, None);
    assert_eq!(name("feature").worktree, None);
    let owner = name("elsewhere").worktree.clone().unwrap();
    assert_eq!(
        ergane_platform::path::real(Path::new(&owner)).unwrap(),
        ergane_platform::path::real(&wt).unwrap()
    );
    assert_eq!(
        b.remote.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(),
        ["origin/main"]
    );
    // 연결된 worktree에서 보면 메인 폴더의 브랜치가 다른 worktree 소유다.
    let b2 = ops::branches(&open(&wt).await).await.unwrap();
    assert_eq!(b2.current.as_deref(), Some("elsewhere"));
    assert!(
        b2.local
            .iter()
            .find(|l| l.name == "main")
            .unwrap()
            .worktree
            .is_some()
    );
    assert_eq!(
        b2.local
            .iter()
            .find(|l| l.name == "elsewhere")
            .unwrap()
            .worktree,
        None
    );
}

#[tokio::test]
async fn switch_moves_to_local_remote_and_new_branches() {
    let (d, remote) = with_remote();
    let other = tempfile::tempdir().unwrap();
    git(
        other.path(),
        &["clone", "-q", remote.path().to_str().unwrap(), "."],
    );
    git(other.path(), &["switch", "-q", "-c", "from-remote"]);
    write(other.path(), "r.txt", "r\n");
    git(other.path(), &["add", "-A"]);
    git(other.path(), &["commit", "-q", "-m", "r"]);
    git(other.path(), &["push", "-q", "origin", "from-remote"]);
    git(d.path(), &["fetch", "-q"]);
    let r = open(d.path()).await;
    ops::switch(&r, "remote", "origin/from-remote")
        .await
        .unwrap();
    assert_eq!(git(d.path(), &["branch", "--show-current"]), "from-remote");
    assert_eq!(
        git(d.path(), &["rev-parse", "--abbrev-ref", "@{u}"]),
        "origin/from-remote"
    );
    ops::switch(&r, "local", "main").await.unwrap();
    // 같은 이름의 지역 브랜치가 있으면 새로 만들지 않고 그리로 옮긴다.
    ops::switch(&r, "remote", "origin/from-remote")
        .await
        .unwrap();
    assert_eq!(git(d.path(), &["branch", "--show-current"]), "from-remote");
    ops::switch(&r, "new", "feature/new").await.unwrap();
    assert_eq!(git(d.path(), &["branch", "--show-current"]), "feature/new");
}

#[tokio::test]
async fn switch_new_branch_keeps_uncommitted_changes_and_rejects_bad_names() {
    let d = fresh();
    write(d.path(), "a.txt", "dirty\n");
    let r = open(d.path()).await;
    ops::switch(&r, "new", "topic").await.unwrap();
    assert_eq!(
        std::fs::read_to_string(d.path().join("a.txt")).unwrap(),
        "dirty\n"
    );
    for bad in ["-c", "has space", "a..b", ""] {
        let e = ops::switch(&r, "new", bad).await.unwrap_err();
        assert_eq!(e.kind, "invalid", "{bad}");
    }
}

// ─── 감시 ───

#[test]
fn watch_filter_ignores_objects_logs_hooks_and_lock_files() {
    for yes in [
        "HEAD",
        "index",
        "refs/heads/main",
        "packed-refs",
        "MERGE_HEAD",
        "rebase-merge/head-name",
    ] {
        assert!(watch::relevant(Path::new(yes)), "{yes}");
    }
    for no in [
        "objects/ab/cdef",
        "logs/HEAD",
        "hooks/pre-commit",
        "index.lock",
        "refs/heads/main.lock",
        "FETCH_HEAD",
    ] {
        assert!(!watch::relevant(Path::new(no)), "{no}");
    }
}

fn watching(r: &Repo, cwd: &str) -> (watch::Handle, mpsc::Receiver<serde_json::Value>) {
    watching_with(r, cwd, false)
}

/// `work_tree`가 참이면 작업 트리의 파일 변경도 지켜본다.
fn watching_with(
    r: &Repo,
    cwd: &str,
    work_tree: bool,
) -> (watch::Handle, mpsc::Receiver<serde_json::Value>) {
    let (tx, rx) = mpsc::channel();
    let sinks = Sinks::default();
    sinks.replace(move |m| tx.send(m.clone()).is_ok());
    let wt = work_tree.then(|| {
        let top = r.top.clone();
        let load = move || -> std::collections::HashSet<String> {
            git(&top, &["ls-files", "-z"])
                .split('\0')
                .filter(|p| !p.is_empty())
                .map(str::to_string)
                .collect()
        };
        watch::WorkTree {
            top: r.top.clone(),
            tracked: load(),
            reload: Arc::new(load),
        }
    });
    let hub = Hub::default();
    let h = watch::start(&hub, cwd.to_string(), &r.git_dir, &r.common_dir, wt, sinks);
    std::thread::sleep(Duration::from_millis(300));
    (h, rx)
}

#[tokio::test]
async fn watch_gathers_a_commit_made_outside_the_panel() {
    let d = fresh();
    let r = open(d.path()).await;
    let cwd = d.path().to_str().unwrap();
    let (_h, rx) = watching(&r, cwd);
    write(d.path(), "b.txt", "b\n");
    git(d.path(), &["add", "-A"]);
    git(d.path(), &["commit", "-q", "-m", "outside"]);
    let msg = rx.recv_timeout(Duration::from_secs(5)).expect("변경 알림");
    assert_eq!(msg["cwd"], cwd);
    // 묶음: add와 commit이 저마다 내는 여러 변경이 모인다. 두 명령 사이가 벌어지면 하나씩 둘이다.
    let more = std::iter::from_fn(|| rx.recv_timeout(Duration::from_millis(900)).ok()).count();
    assert!(more <= 1, "{more}");
}

#[tokio::test]
async fn watch_on_linked_worktree_sees_its_own_commits_and_shared_ref_changes() {
    let d = fresh();
    let tree = tempfile::tempdir().unwrap();
    let wt = tree.path().join("wt");
    git(
        d.path(),
        &["worktree", "add", "-q", wt.to_str().unwrap(), "-b", "topic"],
    );
    let r = open(&wt).await;
    let (_h, rx) = watching(&r, wt.to_str().unwrap());
    write(&wt, "w.txt", "w\n");
    git(&wt, &["add", "-A"]);
    git(&wt, &["commit", "-q", "-m", "in worktree"]);
    rx.recv_timeout(Duration::from_secs(5))
        .expect("worktree 안 커밋 알림");
    while rx.try_recv().is_ok() {}
    // 공통 git 디렉터리의 브랜치 이동도 본다.
    git(d.path(), &["branch", "other"]);
    rx.recv_timeout(Duration::from_secs(5))
        .expect("공통 refs 알림");
}

#[tokio::test]
async fn reading_status_does_not_touch_the_index_so_watch_does_not_loop() {
    let d = fresh();
    write(d.path(), "a.txt", "changed but unstaged\n");
    let r = open(d.path()).await;
    let (_h, rx) = watching(&r, d.path().to_str().unwrap());
    for _ in 0..3 {
        status::read(&r).await.unwrap();
    }
    assert!(rx.recv_timeout(Duration::from_millis(900)).is_err());
}

// ─── 검토 라운드 1 ───

/// 병합 충돌 하나와 스테이징된 새 파일 하나가 있는 저장소.
fn conflicted_with_staged_file() -> TempDir {
    let d = fresh();
    git(d.path(), &["switch", "-q", "-c", "side"]);
    write(d.path(), "a.txt", "side\n");
    git(d.path(), &["commit", "-q", "-am", "side"]);
    git(d.path(), &["switch", "-q", "main"]);
    write(d.path(), "a.txt", "main\n");
    git(d.path(), &["commit", "-q", "-am", "main"]);
    let r = Command::new("git")
        .current_dir(d.path())
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args(["merge", "side"])
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .output()
        .unwrap();
    assert!(!r.status.success());
    write(d.path(), "new.txt", "n\n");
    git(d.path(), &["add", "new.txt"]);
    d
}

#[tokio::test]
async fn unstage_all_unstages_shown_files_but_keeps_the_conflict_and_the_merge() {
    let d = conflicted_with_staged_file();
    let r = open(d.path()).await;
    ops::unstage(&r, None).await.unwrap();
    let s = status::read(&r).await.unwrap();
    assert!(s.staged.is_empty());
    assert_eq!(s.operation.as_deref(), Some("merge"));
    assert_eq!(s.conflicts, 1);
    assert!(!git(d.path(), &["ls-files", "-u"]).is_empty());
}

#[tokio::test]
async fn stage_all_stages_changes_but_does_not_mark_the_conflict_resolved() {
    let d = conflicted_with_staged_file();
    write(d.path(), "other.txt", "o\n");
    let r = open(d.path()).await;
    ops::stage(&r, None).await.unwrap();
    let s = status::read(&r).await.unwrap();
    assert!(s.staged.iter().any(|c| c.path == "other.txt"));
    assert_eq!(s.conflicts, 1);
}

#[tokio::test]
async fn versions_refuse_to_read_through_a_symlinked_directory_that_leaves_the_repo() {
    let outside = tempfile::tempdir().unwrap();
    std::fs::write(outside.path().join("secret.txt"), "secret\n").unwrap();
    let d = fresh();
    symlink(outside.path(), d.path().join("link")).unwrap();
    symlink("a.txt", d.path().join("inner_link")).unwrap();
    let r = open(d.path()).await;
    let e = read_versions(&r, "link/secret.txt", "worktree", None, false)
        .await
        .unwrap_err();
    assert_eq!(e.kind, "outside-root");
    // 파일 자체가 링크면 가리키는 글이 내용이다(git이 저장하는 것).
    let v = read_versions(&r, "inner_link", "worktree", None, false)
        .await
        .unwrap();
    assert_eq!(v.new.as_deref(), Some("a.txt"));
}

#[tokio::test]
async fn versions_follow_a_symlinked_directory_that_stays_inside_the_repo() {
    let d = fresh();
    write(d.path(), "real/f.txt", "inside\n");
    symlink("real", d.path().join("alias")).unwrap();
    let v = read_versions(
        &open(d.path()).await,
        "alias/f.txt",
        "worktree",
        None,
        false,
    )
    .await
    .unwrap();
    assert_eq!(v.new.as_deref(), Some("inside\n"));
}

/// 원격에만 있는 브랜치 `topic`을 올린 사본과, 그 원격을 받아 둔 저장소.
fn remote_with_topic() -> (TempDir, TempDir) {
    let (d, remote) = with_remote();
    let other = tempfile::tempdir().unwrap();
    git(
        other.path(),
        &["clone", "-q", remote.path().to_str().unwrap(), "."],
    );
    git(other.path(), &["switch", "-q", "-c", "topic"]);
    write(other.path(), "t.txt", "t\n");
    git(other.path(), &["add", "-A"]);
    git(other.path(), &["commit", "-q", "-m", "remote topic"]);
    git(other.path(), &["push", "-q", "origin", "topic"]);
    git(d.path(), &["fetch", "-q"]);
    (d, remote)
}

#[tokio::test]
async fn switch_remote_does_not_hijack_a_same_named_local_branch_that_tracks_something_else() {
    let (d, _remote) = remote_with_topic();
    git(d.path(), &["branch", "topic"]); // main에서 만든 사용자의 지역 브랜치, 상류 없음
    let mine = git(d.path(), &["rev-parse", "topic"]);
    let r = open(d.path()).await;
    ops::switch(&r, "remote", "origin/topic").await.unwrap();
    assert_eq!(git(d.path(), &["branch", "--show-current"]), "");
    assert_eq!(
        git(d.path(), &["rev-parse", "HEAD"]),
        git(d.path(), &["rev-parse", "origin/topic"])
    );
    assert_eq!(git(d.path(), &["rev-parse", "topic"]), mine);
}

#[tokio::test]
async fn switch_remote_goes_to_the_local_branch_only_when_it_tracks_that_remote_branch() {
    let (d, _remote) = remote_with_topic();
    git(d.path(), &["branch", "--track", "topic", "origin/topic"]);
    ops::switch(&open(d.path()).await, "remote", "origin/topic")
        .await
        .unwrap();
    assert_eq!(git(d.path(), &["branch", "--show-current"]), "topic");
}

#[tokio::test]
async fn versions_of_a_submodule_are_subproject_commit_lines_with_dirty_mark() {
    let sub = tempfile::tempdir().unwrap();
    git(sub.path(), &["init", "-q", "-b", "main"]);
    write(sub.path(), "s.txt", "s1\n");
    git(sub.path(), &["add", "-A"]);
    git(sub.path(), &["commit", "-q", "-m", "s1"]);
    let d = fresh();
    git(
        d.path(),
        &[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "add",
            "-q",
            sub.path().to_str().unwrap(),
            "sub",
        ],
    );
    git(d.path(), &["commit", "-q", "-m", "add sub"]);
    let old = git(d.path(), &["rev-parse", "HEAD:sub"]);
    let inner = d.path().join("sub");
    write(&inner, "s.txt", "s2\n");
    git(&inner, &["commit", "-q", "-am", "s2"]);
    let new = git(&inner, &["rev-parse", "HEAD"]);
    let r = open(d.path()).await;
    let v = read_versions(&r, "sub", "worktree", None, false)
        .await
        .unwrap();
    assert_eq!(v.old, Some(format!("Subproject commit {old}\n")));
    assert_eq!(v.new, Some(format!("Subproject commit {new}\n")));
    // 서브모듈 안에 고친 파일이 있으면 -dirty.
    write(&inner, "s.txt", "s3\n");
    let v = read_versions(&r, "sub", "worktree", None, false)
        .await
        .unwrap();
    assert_eq!(v.new, Some(format!("Subproject commit {new}-dirty\n")));
    // 스테이징 뒤 staged: HEAD ↔ 인덱스.
    git(d.path(), &["add", "sub"]);
    let v = read_versions(&r, "sub", "staged", None, false)
        .await
        .unwrap();
    assert_eq!(v.old, Some(format!("Subproject commit {old}\n")));
    assert_eq!(v.new, Some(format!("Subproject commit {new}\n")));
    // 커밋 뒤 commit: 부모 ↔ 커밋.
    git(&inner, &["checkout", "-q", "--", "."]);
    git(d.path(), &["commit", "-q", "-m", "bump sub"]);
    let head = git(d.path(), &["rev-parse", "HEAD"]);
    let v = read_versions(&r, "sub", "commit", Some(&head), false)
        .await
        .unwrap();
    assert_eq!(
        (v.old, v.new),
        (
            Some(format!("Subproject commit {old}\n")),
            Some(format!("Subproject commit {new}\n"))
        )
    );
}

#[tokio::test]
async fn watch_with_work_tree_sees_file_edits_but_not_ignored_paths_or_git_internals() {
    let tree = tempfile::tempdir().unwrap();
    git(tree.path(), &["init", "-q", "-b", "main"]);
    write(tree.path(), ".gitignore", "ignored/\n*.log\n");
    write(tree.path(), "a.txt", "a\n");
    git(tree.path(), &["add", "-A"]);
    git(tree.path(), &["commit", "-q", "-m", "first"]);
    let r = open(tree.path()).await;
    let (_h, rx) = watching_with(&r, tree.path().to_str().unwrap(), true);
    write(tree.path(), "ignored/x.txt", "x\n");
    write(tree.path(), "debug.log", "x\n");
    assert!(
        rx.recv_timeout(Duration::from_millis(900)).is_err(),
        "무시되는 경로의 변경은 알리지 않는다"
    );
    write(tree.path(), "a.txt", "edited\n");
    rx.recv_timeout(Duration::from_secs(5))
        .expect("작업 파일 변경 알림");
    // 한 번에 여러 파일을 고쳐도 알림은 한 번이다.
    while rx.try_recv().is_ok() {}
    for i in 0..5 {
        write(tree.path(), &format!("burst{i}.txt"), "b\n");
    }
    rx.recv_timeout(Duration::from_secs(5)).expect("묶음 알림");
    assert!(rx.recv_timeout(Duration::from_millis(900)).is_err());
}

#[tokio::test]
async fn watch_without_work_tree_ignores_plain_file_edits() {
    let d = fresh();
    let r = open(d.path()).await;
    let (_h, rx) = watching_with(&r, d.path().to_str().unwrap(), false);
    write(d.path(), "a.txt", "edited\n");
    assert!(rx.recv_timeout(Duration::from_millis(900)).is_err());
}

#[tokio::test]
async fn watch_with_work_tree_on_a_linked_worktree_sees_its_file_edits() {
    let d = fresh();
    let tree = tempfile::tempdir().unwrap();
    let wt = tree.path().join("wt");
    git(
        d.path(),
        &["worktree", "add", "-q", wt.to_str().unwrap(), "-b", "topic"],
    );
    let r = open(&wt).await;
    let (_h, rx) = watching_with(&r, wt.to_str().unwrap(), true);
    write(&wt, "a.txt", "edited in worktree\n");
    rx.recv_timeout(Duration::from_secs(5))
        .expect("worktree 파일 변경 알림");
}

// ─── 검토 라운드 2 ───

#[tokio::test]
async fn stage_and_unstage_all_survive_changes_too_big_for_the_command_line() {
    let d = fresh();
    // 경로 9000개 × 약 165자 ≈ 1.5MB — 인자로 넘기면 운영체제 인자 길이 제한(macOS 1MiB)을 넘는다.
    let long = "n".repeat(150);
    for i in 0..9000 {
        write(d.path(), &format!("deep/{long}{i}.txt"), "x\n");
    }
    let r = open(d.path()).await;
    ops::stage(&r, None).await.unwrap();
    assert_eq!(status::read(&r).await.unwrap().staged.len(), 9000);
    ops::unstage(&r, None).await.unwrap();
    let s = status::read(&r).await.unwrap();
    assert!(s.staged.is_empty());
    assert_eq!(s.changes.len(), 9000);
}

#[tokio::test]
async fn versions_of_a_submodule_stay_subproject_lines_even_when_its_commit_exists_in_the_parent_repo()
 {
    let sub = tempfile::tempdir().unwrap();
    git(sub.path(), &["init", "-q", "-b", "main"]);
    write(sub.path(), "s.txt", "s1\n");
    git(sub.path(), &["add", "-A"]);
    git(sub.path(), &["commit", "-q", "-m", "s1"]);
    let d = fresh();
    git(
        d.path(),
        &[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "add",
            "-q",
            sub.path().to_str().unwrap(),
            "sub",
        ],
    );
    git(d.path(), &["commit", "-q", "-m", "add sub"]);
    // 서브모듈의 커밋 객체를 상위 저장소에도 가져다 둔다(예: 같은 원격에서 받은 경우).
    git(
        d.path(),
        &["fetch", "-q", sub.path().to_str().unwrap(), "main"],
    );
    let sha = git(d.path(), &["rev-parse", "HEAD:sub"]);
    assert_eq!(git(d.path(), &["cat-file", "-t", &sha]), "commit");
    let head = git(d.path(), &["rev-parse", "HEAD"]);
    let r = open(d.path()).await;
    let v = read_versions(&r, "sub", "commit", Some(&head), false)
        .await
        .unwrap();
    assert_eq!(v.new, Some(format!("Subproject commit {sha}\n")));
    let v = read_versions(&r, "sub", "worktree", None, false)
        .await
        .unwrap();
    assert_eq!(v.old, Some(format!("Subproject commit {sha}\n")));
}

#[tokio::test]
async fn watch_with_work_tree_follows_nested_gitignore_but_never_hides_tracked_files() {
    let tree = tempfile::tempdir().unwrap();
    git(tree.path(), &["init", "-q", "-b", "main"]);
    write(tree.path(), ".gitignore", "ignored/\n");
    write(tree.path(), "sub/.gitignore", "*.tmp\n");
    write(tree.path(), "ignored/kept.txt", "k\n");
    write(tree.path(), "a.txt", "a\n");
    git(tree.path(), &["add", "-A"]);
    git(tree.path(), &["add", "-f", "ignored/kept.txt"]);
    git(tree.path(), &["commit", "-q", "-m", "first"]);
    let r = open(tree.path()).await;
    let (_h, rx) = watching_with(&r, tree.path().to_str().unwrap(), true);
    // 하위 .gitignore가 빼는 파일과 무시된 폴더의 추적하지 않는 파일은 알리지 않는다.
    write(tree.path(), "sub/x.tmp", "x\n");
    write(tree.path(), "ignored/untracked.txt", "u\n");
    assert!(rx.recv_timeout(Duration::from_millis(900)).is_err());
    // 무시 패턴에 걸려도 추적 중인 파일은 알린다.
    write(tree.path(), "ignored/kept.txt", "changed\n");
    rx.recv_timeout(Duration::from_secs(5))
        .expect("추적 중인 파일의 변경 알림");
}

#[tokio::test]
async fn watch_notifies_within_the_max_delay_even_when_events_never_pause() {
    let tree = tempfile::tempdir().unwrap();
    git(tree.path(), &["init", "-q", "-b", "main"]);
    write(tree.path(), "a.txt", "a\n");
    git(tree.path(), &["add", "-A"]);
    git(tree.path(), &["commit", "-q", "-m", "first"]);
    let r = open(tree.path()).await;
    let (_h, rx) = watching_with(&r, tree.path().to_str().unwrap(), true);
    let dir = tree.path().to_path_buf();
    let writer = std::thread::spawn(move || {
        for i in 0..30 {
            std::fs::write(dir.join("a.txt"), format!("v{i}\n")).unwrap();
            std::thread::sleep(Duration::from_millis(100));
        }
    });
    // 100ms마다 계속 바뀌어도(조용한 틈 300ms가 없어도) 1초 안에 첫 알림이 온다.
    rx.recv_timeout(Duration::from_millis(1800))
        .expect("끊이지 않는 이벤트 속 알림");
    writer.join().unwrap();
}

#[tokio::test]
async fn watch_learns_files_added_to_the_index_after_it_started() {
    let tree = tempfile::tempdir().unwrap();
    git(tree.path(), &["init", "-q", "-b", "main"]);
    write(tree.path(), ".gitignore", "ignored/\n");
    write(tree.path(), "a.txt", "a\n");
    git(tree.path(), &["add", "-A"]);
    git(tree.path(), &["commit", "-q", "-m", "first"]);
    let r = open(tree.path()).await;
    let (_h, rx) = watching_with(&r, tree.path().to_str().unwrap(), true);
    write(tree.path(), "ignored/late.txt", "l\n");
    git(tree.path(), &["add", "-f", "ignored/late.txt"]);
    rx.recv_timeout(Duration::from_secs(5))
        .expect("인덱스 변경 알림");
    while rx.try_recv().is_ok() {}
    write(tree.path(), "ignored/late.txt", "changed\n");
    rx.recv_timeout(Duration::from_secs(5))
        .expect("새로 추적된 파일의 변경 알림");
}

#[tokio::test]
async fn tracked_paths_lists_the_index() {
    let d = fresh();
    write(d.path(), "dir/b.txt", "b\n");
    git(d.path(), &["add", "-A"]);
    let mut got: Vec<String> = ops::tracked_paths(&open(d.path()).await)
        .await
        .into_iter()
        .collect();
    got.sort();
    assert_eq!(got, ["a.txt", "dir/b.txt"]);
}

// ─── 검토 라운드 3 ───

#[tokio::test]
async fn watch_notification_does_not_wait_for_a_slow_tracked_list_reload() {
    let tree = tempfile::tempdir().unwrap();
    git(tree.path(), &["init", "-q", "-b", "main"]);
    write(tree.path(), ".gitignore", "ignored/\n");
    write(tree.path(), "a.txt", "a\n");
    git(tree.path(), &["add", "-A"]);
    git(tree.path(), &["commit", "-q", "-m", "first"]);
    let r = open(tree.path()).await;
    let (tx, rx) = mpsc::channel();
    let sinks = Sinks::default();
    sinks.replace(move |m| tx.send(m.clone()).is_ok());
    let wt = watch::WorkTree {
        top: r.top.clone(),
        tracked: Default::default(),
        // 큰 저장소의 `ls-files`처럼 오래 걸린다.
        reload: Arc::new(|| {
            std::thread::sleep(Duration::from_secs(4));
            Default::default()
        }),
    };
    let hub = Hub::default();
    let _h = watch::start(&hub, "c".into(), &r.git_dir, &r.common_dir, Some(wt), sinks);
    std::thread::sleep(Duration::from_millis(300));
    write(tree.path(), "b.txt", "b\n");
    git(tree.path(), &["add", "b.txt"]); // 인덱스 변경 → 추적 목록 갱신 요청
    rx.recv_timeout(Duration::from_millis(2200))
        .expect("느린 갱신에 막히지 않고 기한 안에 알린다");
}

#[tokio::test]
async fn resubscribe_waits_for_an_update_in_progress_so_stale_handles_cannot_come_back() {
    let d = fresh();
    let g = Git::default();
    g.set_watch(vec![WatchItem {
        cwd: d.path().to_str().unwrap().into(),
        work_tree: false,
    }])
    .await;
    assert_eq!(g.0.handles.lock().unwrap().len(), 1);
    // 갱신이 도는 중(잠금을 쥔 중)에 새 문서가 다시 구독한다.
    let busy = g.0.updating.lock().await;
    let g2 = g.clone();
    let task = tokio::spawn(async move { g2.resubscribe(|_| true).await });
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(
        !task.is_finished(),
        "갱신이 끝나기 전에 다시 구독이 끝나면 갱신이 오래된 감시를 도로 넣을 수 있다"
    );
    drop(busy);
    task.await.unwrap();
    assert!(g.0.handles.lock().unwrap().is_empty());
}

// 잡는 결함: 그래프 호버의 커밋 정보가 메시지 본문을 잘라 먹거나, 변경 규모를 틀리게 세거나(병합은 첫 부모 대비),
// GitHub가 아닌 원격에 GitHub 주소를 만든다.
#[tokio::test]
async fn commit_detail_reads_author_message_and_size_and_github_url() {
    let d = fresh();
    write(d.path(), "a.txt", "one\ntwo\nthree\n");
    write(d.path(), "b.txt", "b\n");
    git(d.path(), &["add", "-A"]);
    git(
        d.path(),
        &["commit", "-q", "-m", "제목 줄\n\n본문 첫 줄\n본문 둘째 줄"],
    );
    let r = open(d.path()).await;
    let head = git(d.path(), &["rev-parse", "HEAD"]);
    let c = history::commit_detail(&r, &head).await.unwrap();
    assert_eq!(c.message, "제목 줄\n\n본문 첫 줄\n본문 둘째 줄");
    assert_eq!((c.files, c.insertions, c.deletions), (2, 3, 0));
    assert!(!c.author.is_empty() && c.date.contains('T'));
    assert_eq!(c.web_url, None, "원격이 없으면 주소도 없다");
    assert!(history::commit_detail(&r, "--all").await.is_err());

    assert_eq!(
        history::parse_shortstat(" 1 file changed, 1 deletion(-)"),
        (1, 0, 1)
    );
    for remote in [
        "git@github.com:o/r.git",
        "https://github.com/o/r",
        "ssh://git@github.com/o/r.git/",
    ] {
        assert_eq!(
            history::github_commit_url(remote, "abc").as_deref(),
            Some("https://github.com/o/r/commit/abc")
        );
    }
    assert_eq!(
        history::github_commit_url("https://gitlab.com/o/r.git", "abc"),
        None
    );
    assert_eq!(
        history::github_commit_url("https://github.com/o", "abc"),
        None
    );
}
