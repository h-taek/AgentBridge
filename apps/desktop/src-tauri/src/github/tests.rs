//! github 모듈 시험. 가짜 `gh` 실행 파일(셸 스크립트)과 임시 레포만 쓴다(실제 네트워크·사용자 GitHub 계정 없음).
#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::{Value, json};
use tempfile::TempDir;

use super::checks::{self, Checks};
use super::gh::Gh;
use super::lists;
use super::pr;
use super::repo::{self, Repo, parse_remote};

/// 두 쪽의 내용을 글로 읽는다.
async fn read_versions(
    gh: &Gh,
    cwd: &str,
    pin: Option<&str>,
    number: u64,
    path: &str,
) -> crate::error::AppResult<crate::compare::Read> {
    pr::file_versions(gh, cwd, pin, number, path, None)
        .await
        .map(Into::into)
}

fn git(dir: &Path, args: &[&str]) {
    let out = Command::new("git")
        .current_dir(dir)
        .args(args)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}");
}

/// 원격 `origin`이 `url`인 빈 저장소.
fn repo_with_origin(url: &str) -> TempDir {
    let d = tempfile::tempdir().unwrap();
    git(d.path(), &["init", "-q", "-b", "main"]);
    git(d.path(), &["remote", "add", "origin", url]);
    d
}

fn github_repo() -> TempDir {
    repo_with_origin("https://github.com/octo/demo.git")
}

/// 가짜 `gh`. `arms`는 셸 `case "$*"`의 가지들이다. 부른 인자는 `calls.log`, 작업 폴더는 `pwd.log`, `-F -`로 받은 표준 입력은
/// `stdin.txt`에 남는다. 어느 가지에도 안 맞으면 실패한다.
struct Fake {
    dir: TempDir,
}

impl Fake {
    fn new(arms: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let script = format!(
            "#!/bin/sh\nD=\"$(dirname \"$0\")\"\nprintf '%s\\n' \"$*\" >> \"$D/calls.log\"\npwd >> \"$D/pwd.log\"\n\
             case \"$*\" in *\"-F -\"*) cat > \"$D/stdin.txt\" ;; esac\n\
             case \"$*\" in\n{arms}\nesac\necho \"unexpected: $*\" >&2\nexit 1\n"
        );
        let bin = dir.path().join("gh");
        std::fs::write(&bin, script).unwrap();
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
        Self { dir }
    }

    fn gh(&self) -> Gh {
        Gh::with_bin(self.dir.path().join("gh"))
    }

    fn calls(&self) -> Vec<String> {
        std::fs::read_to_string(self.dir.path().join("calls.log"))
            .unwrap_or_default()
            .lines()
            .map(str::to_string)
            .collect()
    }

    fn called(&self, needle: &str) -> bool {
        self.calls().iter().any(|c| c.contains(needle))
    }

    fn stdin(&self) -> String {
        std::fs::read_to_string(self.dir.path().join("stdin.txt")).unwrap_or_default()
    }

    fn pwds(&self) -> Vec<PathBuf> {
        std::fs::read_to_string(self.dir.path().join("pwd.log"))
            .unwrap_or_default()
            .lines()
            .map(PathBuf::from)
            .collect()
    }
}

fn cwd(d: &TempDir) -> String {
    d.path().to_str().unwrap().to_string()
}

fn reason(e: &crate::error::AppError) -> Option<&str> {
    e.data.as_ref()?.get("reason")?.as_str()
}

// ─── 원격 주소 ───

// 잡는 결함: 원격 주소 형식(https · scp형 ssh · ssh:// · 포트 · .git)마다 소유자/레포를 못 읽거나, GitHub가 아닌 원격·로컬 경로를
// GitHub로 착각해 엉뚱한 레포의 PR을 보인다.
#[test]
fn parse_remote_reads_github_forms_and_rejects_the_rest() {
    let repo = |o: &str, n: &str| {
        Some(Repo {
            host: "github.com".into(),
            owner: o.into(),
            name: n.into(),
        })
    };
    for url in [
        "https://github.com/octo/demo.git",
        "https://github.com/octo/demo",
        "https://github.com/octo/demo/",
        "https://user:token@github.com/octo/demo.git",
        "git@github.com:octo/demo.git",
        "ssh://git@github.com/octo/demo.git",
        "ssh://git@ssh.github.com:443/octo/demo.git",
        "git://github.com/octo/demo.git\n",
        "HTTPS://GitHub.com/octo/demo.git",
    ] {
        assert_eq!(parse_remote(url), repo("octo", "demo"), "{url}");
    }
    for url in [
        "https://gitlab.com/octo/demo.git",
        "git@bitbucket.org:octo/demo.git",
        "https://github.com/octo",
        "https://github.com/octo/demo/extra",
        "/tmp/some/local/remote",
        "../relative/remote.git",
        "file:///tmp/remote.git",
        "",
    ] {
        assert_eq!(parse_remote(url), None, "{url}");
    }
}

// 잡는 결함: origin이 GitHub가 아닌데 다른 GitHub 원격(upstream)이 있어도 '원격 없음'으로 보이거나, origin이 있는데 다른 원격을
// 먼저 집어 엉뚱한 레포를 본다.
#[tokio::test]
async fn find_prefers_origin_and_falls_back_to_another_github_remote() {
    let d = repo_with_origin("https://gitlab.com/x/y.git");
    git(
        d.path(),
        &["remote", "add", "zzz", "git@github.com:late/one.git"],
    );
    git(
        d.path(),
        &[
            "remote",
            "add",
            "alpha",
            "https://github.com/first/alpha.git",
        ],
    );
    let (_, found) = repo::find(&cwd(&d), None).await.unwrap();
    assert_eq!(
        (found.owner.as_str(), found.name.as_str()),
        ("first", "alpha")
    );

    git(
        d.path(),
        &[
            "remote",
            "set-url",
            "origin",
            "https://github.com/me/mine.git",
        ],
    );
    let (_, found) = repo::find(&cwd(&d), None).await.unwrap();
    assert_eq!((found.owner.as_str(), found.name.as_str()), ("me", "mine"));
}

// 잡는 결함: GitHub 원격이 없거나 git 저장소가 아닌 폴더에서 오류 종류가 갈려 화면이 '이 레포는 GitHub 원격이 없다' 안내를 못 고른다.
#[tokio::test]
async fn non_github_folders_report_no_github_remote_without_calling_gh() {
    let fake = Fake::new("*) exit 0;;");
    let local = repo_with_origin("/tmp/not-a-network-remote");
    let plain = tempfile::tempdir().unwrap();
    for dir in [&local, &plain] {
        let e = lists::overview(&fake.gh(), &cwd(dir), None, &Default::default())
            .await
            .unwrap_err();
        assert_eq!(e.kind, "invalid");
        assert_eq!(reason(&e), Some("no-github-remote"));
    }
    assert!(fake.calls().is_empty(), "gh를 불렀다: {:?}", fake.calls());
}

// 잡는 결함: 로그인이 없는 gh(종료 코드 4)를 일반 실패로 읽어 `gh auth login` 안내 대신 날 오류 글이 보인다.
// 인터넷이 끊긴 실패는 로그인 없음으로 오인하지 않는다.
#[tokio::test]
async fn logged_out_gh_is_told_apart_from_a_network_failure() {
    let d = github_repo();
    let out = Fake::new(
        "*\"user --jq\"*) echo 'To get started with GitHub CLI, please run:  gh auth login' >&2; exit 4;;",
    );
    let e = repo::context(&out.gh(), &cwd(&d), None).await.unwrap_err();
    assert_eq!(reason(&e), Some("not-logged-in"));

    let offline =
        Fake::new("*\"user --jq\"*) echo 'error connecting to api.github.com' >&2; exit 1;;");
    let e = repo::context(&offline.gh(), &cwd(&d), None)
        .await
        .unwrap_err();
    assert_eq!(e.kind, "io");
    assert!(e.message.contains("error connecting"), "{}", e.message);
}

// ─── 검사 상태 ───

// 잡는 결함: 실패가 하나 있어도 passed로 보이거나, 끝나지 않은 검사를 passed로 보이거나, 건너뜀·중립을 실패로 센다.
#[test]
fn checks_roll_up_failed_over_pending_over_passed() {
    let run = |status: &str, conclusion: &str| json!({ "__typename": "CheckRun", "name": "x", "status": status, "conclusion": conclusion });
    let ctx =
        |state: &str| json!({ "__typename": "StatusContext", "context": "ci", "state": state });
    let cases: Vec<(Vec<Value>, Checks)> = vec![
        (vec![], Checks::None),
        (
            vec![
                run("COMPLETED", "SUCCESS"),
                run("COMPLETED", "NEUTRAL"),
                run("COMPLETED", "SKIPPED"),
            ],
            Checks::Passed,
        ),
        (
            vec![run("COMPLETED", "SUCCESS"), run("IN_PROGRESS", "")],
            Checks::Pending,
        ),
        (
            vec![run("QUEUED", ""), run("COMPLETED", "FAILURE")],
            Checks::Failed,
        ),
        (vec![run("COMPLETED", "CANCELLED")], Checks::Failed),
        (vec![run("COMPLETED", "TIMED_OUT")], Checks::Failed),
        (vec![ctx("SUCCESS")], Checks::Passed),
        (
            vec![ctx("PENDING"), run("COMPLETED", "SUCCESS")],
            Checks::Pending,
        ),
        (vec![ctx("ERROR")], Checks::Failed),
        (vec![ctx("EXPECTED")], Checks::Pending),
        (
            vec![run("WAITING", ""), run("REQUESTED", ""), run("PENDING", "")],
            Checks::Pending,
        ),
        (vec![run("COMPLETED", "STARTUP_FAILURE")], Checks::Failed),
        (vec![run("COMPLETED", "ACTION_REQUIRED")], Checks::Failed),
        (vec![ctx("FAILURE")], Checks::Failed),
    ];
    for (items, want) in cases {
        assert_eq!(
            checks::rollup(Some(&Value::Array(items.clone()))),
            want,
            "{items:?}"
        );
    }
}

// 잡는 결함: 해석하지 못한 검사 응답(배열이 아님 · 모르는 종류 · 필요한 값이 없음 · 항목 하나만 깨짐)을 빈 목록('검사 없음')으로
// 읽어 실패한 검사를 가린 채 Merge가 켜진다. `null`(검사 없음)과는 구분한다.
#[test]
fn unreadable_check_responses_are_not_taken_for_no_checks() {
    let good = json!({ "__typename": "CheckRun", "name": "x", "status": "COMPLETED", "conclusion": "SUCCESS" });
    for bad in [
        json!({}),
        json!("oops"),
        json!([{ "__typename": "Surprise", "name": "x" }]),
        json!([{ "name": "x", "status": "COMPLETED", "conclusion": "FAILURE" }]),
        json!([{ "__typename": "CheckRun", "name": "x" }]),
        json!([{ "__typename": "CheckRun", "name": "x", "status": "COMPLETED" }]),
        json!([{ "__typename": "StatusContext", "context": "ci" }]),
        // 낯선·빈 상태를 '진행 중'이나 '실패 아님'으로 짐작하면 Merge가 켜진다.
        json!([{ "__typename": "CheckRun", "name": "x", "status": "", "conclusion": "" }]),
        json!([{ "__typename": "CheckRun", "name": "x", "status": "SOMETHING_NEW" }]),
        json!([{ "__typename": "CheckRun", "name": "x", "status": "COMPLETED", "conclusion": "" }]),
        json!([{ "__typename": "CheckRun", "name": "x", "status": "COMPLETED", "conclusion": "BRAND_NEW" }]),
        json!([{ "__typename": "StatusContext", "context": "ci", "state": "" }]),
        json!([{ "__typename": "StatusContext", "context": "ci", "state": "MYSTERY" }]),
        json!([good.clone(), { "__typename": "StatusContext" }]),
    ] {
        assert_eq!(checks::rollup(Some(&bad)), Checks::Unreadable, "{bad}");
    }
    assert_eq!(checks::rollup(None), Checks::Unreadable);
    assert_eq!(checks::rollup(Some(&Value::Null)), Checks::None);
    assert_eq!(checks::rollup(Some(&json!([]))), Checks::None);
    assert_eq!(checks::rollup(Some(&json!([good]))), Checks::Passed);
}

// ─── 목록 ───

const OVERVIEW_ARMS: &str = r##"
*"user --jq"*) echo octocat; exit 0;;
*"pr list"*"review-requested:@me"*) cat <<'EOF'
[{"number":14,"title":"pty: 무음 판정을 SilenceWatch로 뺀다","isDraft":false,"headRefName":"feat/pty-silence","author":{"login":"h-taek"},
  "statusCheckRollup":[{"__typename":"CheckRun","name":"build","status":"COMPLETED","conclusion":"SUCCESS"}]}]
EOF
exit 0;;
*"pr list"*"author:@me"*) cat <<'EOF'
[{"number":15,"title":"board","isDraft":true,"headRefName":"b","author":{"login":"octocat"},
  "statusCheckRollup":[{"__typename":"CheckRun","name":"build","status":"IN_PROGRESS","conclusion":""}]},
 {"number":13,"title":"memory","isDraft":false,"headRefName":"m","author":{"login":"octocat"},
  "statusCheckRollup":[{"__typename":"StatusContext","context":"ci","state":"FAILURE"}]}]
EOF
exit 0;;
*"pr list"*) echo '[{"number":14,"title":"t","isDraft":false,"headRefName":"h","author":{"login":"a"},"statusCheckRollup":[]}]'; exit 0;;
*"issue list"*"--assignee @me"*) echo '[{"number":21,"title":"훅이 사라진다","labels":[{"name":"bug","color":"d73a4a"}]}]'; exit 0;;
*"issue list"*"--author @me"*) echo "the 'octo/demo' repository has disabled issues" >&2; exit 1;;
"##;

// 잡는 결함: 묶음마다 검색 조건(@me)이 바뀌거나 섞여 다른 사람의 PR이 '내 것'에 들어가고, 검사 상태가 목록에 안 실리며,
// 이슈를 끈 레포가 오류로 패널 전체를 막는다. 모든 호출이 레포를 `-R`로 못박는지(gh의 기본 레포 프롬프트 방지)도 본다.
#[tokio::test]
async fn overview_reads_five_lists_for_the_origin_repo() {
    let d = github_repo();
    let fake = Fake::new(OVERVIEW_ARMS);
    let o = lists::overview(&fake.gh(), &cwd(&d), None, &Default::default())
        .await
        .unwrap();

    assert_eq!(o.viewer, "octocat");
    assert_eq!(
        (o.repo.owner.as_str(), o.repo.name.as_str()),
        ("octo", "demo")
    );
    assert_eq!(
        o.waiting
            .iter()
            .map(|p| (p.number, p.checks))
            .collect::<Vec<_>>(),
        [(14, Checks::Passed)]
    );
    assert_eq!(
        o.created
            .iter()
            .map(|p| (p.number, p.checks, p.draft))
            .collect::<Vec<_>>(),
        [(15, Checks::Pending, true), (13, Checks::Failed, false)]
    );
    assert_eq!(o.open.len(), 1);
    assert_eq!(o.open[0].checks, Checks::None);
    assert_eq!(o.mine.len(), 1);
    assert_eq!(o.mine[0].labels[0].name, "bug");
    assert!(o.created_issues.is_empty());

    let calls = fake.calls();
    let listing: Vec<&String> = calls.iter().filter(|c| c.contains(" list ")).collect();
    assert_eq!(listing.len(), 5, "{calls:?}");
    for c in listing {
        assert!(c.contains("-R github.com/octo/demo"), "{c}");
    }
}

// 잡는 결함: 이슈 본문이 없을 때(null) 패닉하거나, 다른 레포의 이슈 번호를 읽는다(-R 누락).
#[tokio::test]
async fn issue_reads_title_and_body_for_the_origin_repo() {
    let d = github_repo();
    let fake = Fake::new(
        r##"*"issue view 21"*) echo '{"number":21,"title":"훅이 사라진다","body":null}'; exit 0;;
*"issue view 22"*) echo '{"number":22,"title":"t","body":"본문 둘째 줄"}'; exit 0;;"##,
    );
    let a = lists::issue(&fake.gh(), &cwd(&d), None, 21).await.unwrap();
    assert_eq!(
        (a.number, a.title.as_str(), a.body.as_str()),
        (21, "훅이 사라진다", "")
    );
    let b = lists::issue(&fake.gh(), &cwd(&d), None, 22).await.unwrap();
    assert_eq!(b.body, "본문 둘째 줄");
    assert!(
        fake.calls()
            .iter()
            .all(|c| c.contains("-R github.com/octo/demo"))
    );
}

// ─── PR 파일·내용 ───

const FILES_ARMS: &str = r##"
*"pulls/7/files"*) cat <<'EOF'
[{"filename":"src/new name.txt","previous_filename":"src/old.txt","status":"renamed","additions":1,"deletions":1},
 {"filename":"added.txt","status":"added","additions":3,"deletions":0}]
[{"filename":"bin.dat","status":"modified","additions":0,"deletions":0},
 {"filename":"gone.txt","status":"modified","additions":1,"deletions":1},
 {"filename":"removed.txt","status":"removed","additions":0,"deletions":4}]
EOF
exit 0;;
*"pulls/7 --jq"*) echo "base111 head222"; exit 0;;
*"compare/base111...head222"*) echo merge000; exit 0;;
*"contents/src/old.txt?ref=merge000"*) printf 'old text\n'; exit 0;;
*"contents/src/new%20name.txt?ref=head222"*) printf 'new text\n'; exit 0;;
*"contents/added.txt?ref=head222"*) printf 'added\n'; exit 0;;
*"contents/removed.txt?ref=merge000"*) printf 'was here\n'; exit 0;;
*"contents/bin.dat?ref="*) printf 'a\000b'; exit 0;;
*"contents/gone.txt?ref=merge000"*) echo 'gh: Not Found (HTTP 404)' >&2; exit 1;;
*"contents/gone.txt?ref=head222"*) printf 'now\n'; exit 0;;
"##;

// 잡는 결함: 쪽마다 이어 붙은 파일 목록(`[..][..]`)의 뒷쪽을 잃고, 이름이 바뀐 파일의 옛 쪽을 새 경로로 읽어 빈 쪽을 보이며,
// 공백 든 경로가 깨지고, 새로 더한 파일·지운 파일의 없는 쪽을 읽으려 해 오류가 나고, 이진을 글로 보이며, 고친 파일의
// 조회 실패(404)를 '없는 쪽'으로 읽어 파일 전체가 새 파일처럼 보인다.
#[tokio::test]
async fn pr_file_versions_follow_renames_and_missing_sides() {
    let d = github_repo();
    let fake = Fake::new(FILES_ARMS);
    let gh = fake.gh();
    let c = cwd(&d);

    let files = pr::files(&gh, &c, None, 7).await.unwrap();
    assert_eq!(
        files
            .iter()
            .map(|f| (f.path.as_str(), f.status.as_str()))
            .collect::<Vec<_>>(),
        [
            ("src/new name.txt", "R"),
            ("added.txt", "A"),
            ("bin.dat", "M"),
            ("gone.txt", "M"),
            ("removed.txt", "D")
        ]
    );
    assert_eq!(files[0].previous_path.as_deref(), Some("src/old.txt"));

    let v = read_versions(&gh, &c, None, 7, "src/new name.txt")
        .await
        .unwrap();
    assert_eq!(
        (v.old.as_deref(), v.new.as_deref()),
        (Some("old text\n"), Some("new text\n"))
    );
    assert!(std::path::Path::new(&v.root).is_absolute());

    let v = read_versions(&gh, &c, None, 7, "added.txt").await.unwrap();
    assert_eq!((v.old, v.new.as_deref()), (None, Some("added\n")));
    assert!(
        !fake.called("contents/added.txt?ref=merge000"),
        "새 파일의 옛 쪽을 읽었다"
    );

    let v = read_versions(&gh, &c, None, 7, "removed.txt")
        .await
        .unwrap();
    assert_eq!((v.old.as_deref(), v.new), (Some("was here\n"), None));
    assert!(!fake.called("contents/removed.txt?ref=head222"));

    let v = read_versions(&gh, &c, None, 7, "bin.dat").await.unwrap();
    assert!(v.binary && v.old.is_none() && v.new.is_none());

    // 고친 파일의 옛 쪽이 404면 '없는 쪽'이 아니라 오류다(빈 쪽으로 보이면 파일 전체가 새로 더한 것처럼 보인다).
    let e = read_versions(&gh, &c, None, 7, "gone.txt")
        .await
        .unwrap_err();
    assert!(e.message.contains("404"), "{}", e.message);

    let e = read_versions(&gh, &c, None, 7, "nope.txt")
        .await
        .unwrap_err();
    assert_eq!(e.kind, "not-found");
}

// 잡는 결함: 옛 쪽을 PR이 합쳐질 브랜치의 지금 끝이 아니라 공통 조상(merge base)에서 읽지 않으면, 합치는 브랜치가 앞서간 PR의
// diff에 남이 한 변경이 섞여 보인다. 공통 조상을 못 구했는데 base 커밋으로 대신하면 그 잘못된 diff를 그대로 보인다 — 오류여야 한다.
#[tokio::test]
async fn pr_old_side_comes_from_the_merge_base_and_fails_without_it() {
    let d = github_repo();
    let c = cwd(&d);
    let arms = |compare: &str| {
        format!(
            r##"
*"pulls/7/files"*) echo '[{{"filename":"a.txt","status":"modified","additions":1,"deletions":1}}]'; exit 0;;
*"pulls/7 --jq"*) echo "base111 head222"; exit 0;;
{compare}
*"contents/a.txt?ref=base111"*) printf 'from base\n'; exit 0;;
*"contents/a.txt?ref=merge000"*) printf 'from merge base\n'; exit 0;;
*"contents/a.txt?ref=head222"*) printf 'head\n'; exit 0;;
"##
        )
    };
    let with = Fake::new(&arms("*\"compare/\"*) echo merge000; exit 0;;"));
    let v = read_versions(&with.gh(), &c, None, 7, "a.txt")
        .await
        .unwrap();
    assert_eq!(v.old.as_deref(), Some("from merge base\n"));

    for failing in [
        "*\"compare/\"*) echo 'gh: Not Found (HTTP 404)' >&2; exit 1;;",
        "*\"compare/\"*) exit 0;;",
    ] {
        let without = Fake::new(&arms(failing));
        let e = read_versions(&without.gh(), &c, None, 7, "a.txt")
            .await
            .unwrap_err();
        assert_eq!(
            e.kind,
            if failing.contains("exit 1") {
                "io"
            } else {
                "invalid"
            }
        );
        assert!(
            !without.called("contents/a.txt?ref=base111"),
            "base 커밋으로 대신 읽었다"
        );
    }
}

// 잡는 결함: 경로의 `?`·`#`·공백·한글이 URL을 깨서 다른 파일을 읽거나 404가 난다. `/`는 그대로여야 한다.
#[test]
fn encode_path_escapes_everything_but_slashes_and_unreserved() {
    assert_eq!(pr::encode_path("a/b c#d?e.txt"), "a/b%20c%23d%3Fe.txt");
    assert_eq!(pr::encode_path("한.rs"), "%ED%95%9C.rs");
    assert_eq!(pr::encode_path("a-b_c~d.e/f"), "a-b_c~d.e/f");
}

// ─── PR 설명 ───

const DETAIL_ARMS: &str = r##"
*"user --jq"*) echo octocat; exit 0;;
*"pr view 14"*) cat <<'EOF'
{"number":14,"title":"무음 판정","state":"OPEN","isDraft":false,"url":"https://github.com/octo/demo/pull/14",
 "author":{"login":"h-taek"},"createdAt":"2026-12-01T00:00:00Z","body":"본문","baseRefName":"develop","headRefName":"feat/x","headRefOid":"0123456789abcdef0123456789abcdef01234567",
 "commits":[{"oid":"a"},{"oid":"b"},{"oid":"c"}],"additions":13,"deletions":2,"changedFiles":3,
 "labels":[{"name":"refactor","color":"ededed"}],
 "reviewRequests":[{"__typename":"User","login":"octocat"},{"__typename":"Team","name":"Core","slug":"core"}],
 "latestReviews":[{"author":{"login":"carol"},"state":"CHANGES_REQUESTED"}],
 "reviews":[
   {"id":"R1","author":{"login":"carol"},"state":"CHANGES_REQUESTED","body":"고쳐 주세요","submittedAt":"2026-12-01T03:00:00Z"},
   {"id":"R2","author":{"login":"carol"},"state":"COMMENTED","body":"","submittedAt":"2026-12-01T01:30:00Z"},
   {"id":"R3","author":{"login":"dave"},"state":"PENDING","body":"draft","submittedAt":null}],
 "comments":[{"id":"C1","author":{"login":"h-taek"},"body":"먼저 단 댓글","createdAt":"2026-12-01T02:00:00Z"},
             {"id":"C2","author":null,"body":"지워진 사용자","createdAt":"2026-12-01T04:00:00Z"}],
 "statusCheckRollup":[{"__typename":"CheckRun","name":"build","status":"COMPLETED","conclusion":"SUCCESS","detailsUrl":"https://x/1"},
                      {"__typename":"CheckRun","name":"test","status":"COMPLETED","conclusion":"FAILURE"}],
 "mergeable":"CONFLICTING"}
EOF
exit 0;;
*"pulls/14/comments"*) echo '[{"id":99,"user":{"login":"claude-session"},"body":"순서 고정","created_at":"2026-12-01T01:00:00Z","path":"host.rs","line":21}]'; exit 0;;
"##;

// 잡는 결함: 리뷰·댓글·코드 줄 댓글이 시간순이 아니거나, 글 없는 리뷰 껍데기와 임시 저장 리뷰가 댓글처럼 보이고, 지워진 사용자에서
// 패닉하며, 검사 실패·충돌이 PR 탭의 병합 단추를 끄는 값에 실리지 않는다. 리뷰어는 최근 리뷰가 요청보다 앞선다.
#[tokio::test]
async fn pr_detail_merges_reviews_comments_and_inline_comments_in_time_order() {
    let d = github_repo();
    let fake = Fake::new(DETAIL_ARMS);
    let p = pr::detail(&fake.gh(), &cwd(&d), None, 14).await.unwrap();

    assert_eq!(
        (
            p.state.as_str(),
            p.base.as_str(),
            p.head.as_str(),
            p.commits
        ),
        ("open", "develop", "feat/x", 3)
    );
    assert_eq!(p.head_sha, SHA);
    assert_eq!(p.mergeable, "conflicting");
    assert_eq!(p.checks, Checks::Failed);
    assert_eq!(p.check_items.len(), 2);
    assert_eq!(p.viewer, "octocat");
    assert_eq!(
        p.reviewers
            .iter()
            .map(|r| (r.name.as_str(), r.state.as_str()))
            .collect::<Vec<_>>(),
        [
            ("carol", "changes-requested"),
            ("octocat", "pending"),
            ("core", "pending")
        ]
    );
    assert_eq!(
        p.timeline
            .iter()
            .map(|e| (e.kind.as_str(), e.author.as_str()))
            .collect::<Vec<_>>(),
        [
            ("inline", "claude-session"),
            ("comment", "h-taek"),
            ("review", "carol"),
            ("comment", "ghost")
        ]
    );
    assert_eq!(p.timeline[0].line, Some(21));
    assert_eq!(p.timeline[2].state.as_deref(), Some("changes-requested"));
}

// ─── 쓰기 명령 ───

// 잡는 결함: 리뷰 글이 인자로 새어 셸·gh 인자 해석에 걸리거나(표준 입력으로 보내야 한다), 글 없는 Comment·Request Changes가
// GitHub까지 가서 거절당하고, Approve가 빈 글 때문에 막힌다. 모르는 종류는 보내지 않는다.
#[tokio::test]
async fn review_sends_the_body_on_stdin_and_validates_before_calling() {
    let d = github_repo();
    let c = cwd(&d);
    let fake = Fake::new("*) exit 0;;");
    let gh = fake.gh();

    pr::review(&gh, &c, None, 7, "comment", "  --body 'x' $(rm)\n")
        .await
        .unwrap();
    assert_eq!(
        fake.calls(),
        ["pr review 7 -R github.com/octo/demo --comment -F -"]
    );
    assert_eq!(fake.stdin(), "--body 'x' $(rm)");

    pr::review(&gh, &c, None, 7, "approve", "").await.unwrap();
    assert_eq!(
        fake.calls()[1],
        "pr review 7 -R github.com/octo/demo --approve"
    );

    for (kind, body) in [("comment", "  "), ("request-changes", ""), ("merge", "x")] {
        let e = pr::review(&gh, &c, None, 7, kind, body).await.unwrap_err();
        assert_eq!(e.kind, "invalid", "{kind}");
    }
    assert_eq!(
        fake.calls().len(),
        2,
        "검증에 걸린 것은 gh를 부르면 안 된다"
    );

    pr::comment(&gh, &c, None, 7, "댓글\n").await.unwrap();
    assert_eq!(fake.calls()[2], "pr comment 7 -R github.com/octo/demo -F -");
    assert_eq!(fake.stdin(), "댓글");
    assert_eq!(
        pr::comment(&gh, &c, None, 7, "\n").await.unwrap_err().kind,
        "invalid"
    );
}

// 잡는 결함: Checkout이 지금 폴더가 아니라 앱의 작업 폴더에서 돌아 다른 레포(또는 격리 서브가 아닌 메인 폴더)의 브랜치를 옮긴다.
#[tokio::test]
async fn checkout_runs_gh_inside_the_requested_folder() {
    let d = github_repo();
    let fake = Fake::new("*) exit 0;;");
    pr::checkout(&fake.gh(), &cwd(&d), None, 7).await.unwrap();
    assert_eq!(fake.calls(), ["pr checkout 7 -R github.com/octo/demo"]);
    assert_eq!(
        fake.pwds()[0].canonicalize().unwrap(),
        d.path().canonicalize().unwrap()
    );

    let failing =
        Fake::new("*) echo 'error: Your local changes would be overwritten' >&2; exit 1;;");
    let e = pr::checkout(&failing.gh(), &cwd(&d), None, 7)
        .await
        .unwrap_err();
    assert!(e.message.contains("local changes"), "{}", e.message);
}

// 잡는 결함: 허용되지 않은 방식을 기본으로 골라 병합이 GitHub에서 거절되고, 기본 방식을 못 읽는 환경에서 병합 방식 자체를
// 못 정해 단추가 죽는다.
#[test]
fn merge_method_prefers_the_default_then_the_first_allowed() {
    let cases = [
        (Some("SQUASH"), true, true, true, Some("squash")),
        (Some("REBASE"), true, true, false, Some("merge")),
        (Some("MERGE"), false, true, true, Some("squash")),
        (None, false, false, true, Some("rebase")),
        (Some("WHAT"), false, true, false, Some("squash")),
        (Some("MERGE"), false, false, false, None),
    ];
    for (default, merge, squash, rebase, want) in cases {
        assert_eq!(
            pr::pick_method(default, merge, squash, rebase),
            want,
            "{default:?} {merge} {squash} {rebase}"
        );
    }
}

const SHA: &str = "0123456789abcdef0123456789abcdef01234567";

// 잡는 결함: 기본 병합 방식 필드를 못 읽는 저장소(GraphQL 오류)에서 병합이 통째로 막히거나, 확인 창에서 고른 방식과 실제
// 병합 방식이 달라진다. 숫자처럼 생긴 레포 이름이 정수로 바뀌어 질의가 깨지지 않는지(`-f`)도 본다.
#[tokio::test]
async fn merge_uses_the_repo_default_and_falls_back_when_the_field_is_missing() {
    let d = repo_with_origin("https://github.com/octo/2048.git");
    let c = cwd(&d);
    let ok = Fake::new(
        r##"*"viewerDefaultMergeMethod"*) echo '{"data":{"repository":{"viewerDefaultMergeMethod":"SQUASH","mergeCommitAllowed":true,"squashMergeAllowed":true,"rebaseMergeAllowed":false}}}'; exit 0;;
*"pr merge"*) exit 0;;"##,
    );
    assert_eq!(
        pr::merge_method(&ok.gh(), &c, None).await.unwrap(),
        "squash"
    );
    assert!(ok.called("-f name=2048"), "{:?}", ok.calls());
    assert!(!ok.called("-F "), "{:?}", ok.calls());
    pr::merge(&ok.gh(), &c, None, 7, "squash", SHA)
        .await
        .unwrap();
    // 확인 창에서 본 커밋에만 묶는다(그 사이 새 커밋이 올라오면 gh가 거절한다).
    assert!(
        ok.called(&format!(
            "pr merge 7 -R github.com/octo/2048 --squash --match-head-commit {SHA}"
        )),
        "{:?}",
        ok.calls()
    );

    let old = Fake::new(
        r##"*"viewerDefaultMergeMethod"*) echo 'Field viewerDefaultMergeMethod doesn'"'"'t exist' >&2; exit 1;;
*"graphql"*) echo '{"data":{"repository":{"mergeCommitAllowed":false,"squashMergeAllowed":false,"rebaseMergeAllowed":true}}}'; exit 0;;"##,
    );
    assert_eq!(
        pr::merge_method(&old.gh(), &c, None).await.unwrap(),
        "rebase"
    );

    let none = Fake::new(
        r##"*"graphql"*) echo '{"data":{"repository":{"mergeCommitAllowed":false,"squashMergeAllowed":false,"rebaseMergeAllowed":false}}}'; exit 0;;"##,
    );
    assert_eq!(
        pr::merge_method(&none.gh(), &c, None)
            .await
            .unwrap_err()
            .kind,
        "invalid"
    );
    assert_eq!(
        pr::merge(&ok.gh(), &c, None, 7, "octopus", SHA)
            .await
            .unwrap_err()
            .kind,
        "invalid"
    );
    // 커밋을 모르거나 옵션처럼 생긴 값은 gh까지 가지 않는다.
    for bad in ["", "--admin", "abc"] {
        assert_eq!(
            pr::merge(&ok.gh(), &c, None, 7, "squash", bad)
                .await
                .unwrap_err()
                .kind,
            "invalid"
        );
    }
}

// 잡는 결함: 쪽이 여러 개인 `--paginate` 출력(배열이 이어 붙음)에서 뒤 쪽을 버리거나, 빈 출력에서 오류를 낸다.
#[test]
fn paged_joins_every_page() {
    assert_eq!(pr::paged(b"[1,2][3]\n[]").unwrap().len(), 3);
    assert!(pr::paged(b"").unwrap().is_empty());
    assert!(pr::paged(b"{\"message\":\"x\"}").is_err());
}

// ─── 저장소 고정 ───

// 잡는 결함: PR 탭·패널이 연 저장소를 요청에 싣지 않아, 그 사이 origin이 바뀐 폴더에서 다른 저장소의 같은 번호 PR에 쓰기가
// 나간다(리뷰·댓글·병합·체크아웃). 거절은 gh를 부르기 전에 일어나야 하고, 고정한 저장소가 같으면(대소문자 무시) 그대로 간다.
#[tokio::test]
async fn every_command_refuses_a_repo_that_differs_from_the_pinned_one_before_calling_gh() {
    let d = github_repo();
    let c = cwd(&d);
    let fake = Fake::new("*) echo '[]'; exit 0;;");
    let gh = fake.gh();
    let other = Some("someone/else");

    let errors = [
        pr::files(&gh, &c, other, 7).await.unwrap_err(),
        pr::detail(&gh, &c, other, 7).await.unwrap_err(),
        read_versions(&gh, &c, other, 7, "a.txt").await.unwrap_err(),
        pr::checkout(&gh, &c, other, 7).await.unwrap_err(),
        pr::review(&gh, &c, other, 7, "comment", "x")
            .await
            .unwrap_err(),
        pr::comment(&gh, &c, other, 7, "x").await.unwrap_err(),
        pr::merge_method(&gh, &c, other).await.unwrap_err(),
        pr::merge(&gh, &c, other, 7, "merge", SHA)
            .await
            .unwrap_err(),
        lists::issue(&gh, &c, other, 7).await.unwrap_err(),
        lists::overview(&gh, &c, other, &Default::default())
            .await
            .unwrap_err(),
        lists::group(&gh, &c, other, "open", 100).await.unwrap_err(),
        repo::context(&gh, &c, other).await.unwrap_err(),
    ];
    for e in &errors {
        assert_eq!(reason(e), Some("repo-changed"), "{e:?}");
        assert_eq!(e.data.as_ref().unwrap()["expected"], "someone/else");
        assert_eq!(e.data.as_ref().unwrap()["actual"], "octo/demo");
    }
    assert!(fake.calls().is_empty(), "gh를 불렀다: {:?}", fake.calls());

    // 같은 저장소(대소문자만 다름)는 통과한다.
    pr::comment(&gh, &c, Some("OCTO/Demo"), 7, "x")
        .await
        .unwrap();
    assert_eq!(fake.calls(), ["pr comment 7 -R github.com/octo/demo -F -"]);
}

// 잡는 결함: 폴더의 origin을 바꾼 뒤에도 고정 없이 읽어 새 저장소의 PR이 옛 탭에 섞인다 — 같은 폴더에서 origin을 바꾸면
// 이전에 열었던 저장소 이름으로는 더 못 쓴다.
#[tokio::test]
async fn changing_origin_after_opening_blocks_writes_to_the_old_pin() {
    let d = github_repo();
    let c = cwd(&d);
    let fake = Fake::new("*) exit 0;;");
    pr::merge(&fake.gh(), &c, Some("octo/demo"), 7, "merge", SHA)
        .await
        .unwrap();
    git(
        d.path(),
        &[
            "remote",
            "set-url",
            "origin",
            "https://github.com/fork/demo.git",
        ],
    );
    let e = pr::merge(&fake.gh(), &c, Some("octo/demo"), 7, "merge", SHA)
        .await
        .unwrap_err();
    assert_eq!(reason(&e), Some("repo-changed"));
    assert_eq!(fake.calls().len(), 1, "바뀐 원격으로 병합이 나갔다");
}

// ─── 더 보기 ───

// 잡는 결함: 묶음 한도를 키워도 gh에 안 전해져 '더 보기'가 같은 100건만 다시 보이거나, 다른 묶음까지 한도가 번진다.
// 한도는 한 쪽(100) 밑으로 줄지 않고 1000을 넘지 않는다.
#[tokio::test]
async fn overview_and_group_pass_each_groups_own_limit_to_gh() {
    let d = github_repo();
    let c = cwd(&d);
    let fake = Fake::new(OVERVIEW_ARMS);
    let limits = [("waiting", 200), ("mine", 5000), ("created", 7)]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v))
        .collect();
    lists::overview(&fake.gh(), &c, None, &limits)
        .await
        .unwrap();
    let calls = fake.calls();
    let limit_for = |needle: &str| -> String {
        let call = calls
            .iter()
            .find(|x| x.contains(needle))
            .unwrap_or_else(|| panic!("{needle}: {calls:?}"));
        call.split("--limit ")
            .nth(1)
            .unwrap()
            .split(' ')
            .next()
            .unwrap()
            .to_string()
    };
    assert_eq!(limit_for("review-requested:@me"), "201");
    assert_eq!(limit_for("--search author:@me"), "101");
    assert_eq!(limit_for("--assignee @me"), "1001");
    assert_eq!(
        limit_for(
            "issue list -R github.com/octo/demo --state open --limit 101 --json number,title,labels --author @me"
        ),
        "101"
    );

    let items = lists::group(&fake.gh(), &c, None, "created", 300)
        .await
        .unwrap();
    assert!(matches!(items.items, lists::Items::Prs(ref v) if v.len() == 2));
    assert!(fake.called("--limit 301"));
    let issues = lists::group(&fake.gh(), &c, None, "mine", 100)
        .await
        .unwrap();
    assert!(matches!(issues.items, lists::Items::Issues(ref v) if v.len() == 1));
    assert_eq!(
        lists::group(&fake.gh(), &c, None, "nope", 100)
            .await
            .unwrap_err()
            .kind,
        "invalid"
    );
}

// ─── 검사 판독 실패 ───

// 잡는 결함: 읽지 못한 검사 응답이 빈 목록이 되어 PR 탭이 '검사 없음'으로 보이고 Merge가 켜진다. 상세와 목록 모두 `unreadable`이어야 한다.
#[tokio::test]
async fn unreadable_checks_surface_as_unreadable_in_detail_and_lists() {
    let d = github_repo();
    let c = cwd(&d);
    let fake = Fake::new(
        r##"*"user --jq"*) echo octocat; exit 0;;
*"pr view 14"*) echo '{"number":14,"title":"t","state":"OPEN","statusCheckRollup":{"surprise":true},"mergeable":"MERGEABLE"}'; exit 0;;
*"pulls/14/comments"*) echo '[]'; exit 0;;
*"pr list"*) echo '[{"number":1,"title":"t","isDraft":false,"headRefName":"h","author":{"login":"a"}},{"number":2,"title":"t","isDraft":false,"headRefName":"h","author":{"login":"a"},"statusCheckRollup":[{"__typename":"CheckRun","name":"x","status":"COMPLETED","conclusion":"FAILURE"}]}]'; exit 0;;
*"issue list"*) echo '[]'; exit 0;;"##,
    );
    let p = pr::detail(&fake.gh(), &c, None, 14).await.unwrap();
    assert_eq!(p.checks, Checks::Unreadable);
    assert!(p.check_items.is_empty());
    let o = lists::overview(&fake.gh(), &c, None, &Default::default())
        .await
        .unwrap();
    assert_eq!(
        o.open.iter().map(|x| x.checks).collect::<Vec<_>>(),
        [Checks::Unreadable, Checks::Failed]
    );
}

// ─── 실제로 더 있는지 ───

/// `count`개짜리 PR 목록을 내는 셸 조각.
fn prs_json(count: u32) -> String {
    format!(
        r#"awk 'BEGIN{{printf "["; for(i=1;i<={count};i++){{printf "%s{{\"number\":%d,\"title\":\"t\",\"isDraft\":false,\"headRefName\":\"h\",\"author\":{{\"login\":\"a\"}},\"statusCheckRollup\":[]}}", (i>1?",":""), i}}; print "]"}}'"#
    )
}

// 잡는 결함: 한도와 같은 건수가 왔다는 이유만으로 '더 있다'고 보여(정확히 100건인 묶음에 헛된 더 보기), 또는 1000건 상한에서 더 있어도
// 알리지 못한다. 한 건 더 읽어 실제로 더 있을 때만 `more`이고, 보이는 건수는 한도를 넘지 않는다.
#[tokio::test]
async fn more_is_reported_only_when_one_more_item_really_exists() {
    let d = github_repo();
    let c = cwd(&d);
    let arms = format!(
        r##"*"user --jq"*) echo octocat; exit 0;;
*"review-requested:@me"*) {w}; exit 0;;
*"--search author:@me"*) {cr}; exit 0;;
*"pr list"*) {o}; exit 0;;
*"issue list"*) echo '[]'; exit 0;;"##,
        w = prs_json(101),
        cr = prs_json(100),
        o = prs_json(3),
    );
    let fake = Fake::new(&arms);
    let o = lists::overview(&fake.gh(), &c, None, &Default::default())
        .await
        .unwrap();
    assert_eq!((o.waiting.len(), o.more.waiting), (100, true));
    assert_eq!((o.created.len(), o.more.created), (100, false));
    assert_eq!((o.open.len(), o.more.open), (3, false));
    assert!(!o.more.mine && !o.more.created_issues);

    // 상한(1000)에서도 한 건 더 있으면 `more`이고 보이는 건수는 1000이다.
    let cap = Fake::new(&format!(
        r##"*"user --jq"*) echo octocat; exit 0;;
*"--limit 1001"*) {big}; exit 0;;"##,
        big = prs_json(1001),
    ));
    let g = lists::group(&cap.gh(), &c, None, "open", 5000)
        .await
        .unwrap();
    assert!(g.more);
    assert!(matches!(g.items, lists::Items::Prs(ref v) if v.len() == 1000));
}

// 잡는 결함: 검색으로 읽는 묶음은 gh가 1000건에서 끊어 한도 1000에서 한 건 더 읽을 수 없는데, 그 상한에서 더 있다고 알리지 못한다.
// (한도 아래에서는 한 건 더 읽어 정확히 가른다. 검색이 아닌 묶음은 1001건까지 읽는다.)
#[tokio::test]
async fn search_groups_at_the_cap_report_more_when_the_cap_was_filled() {
    let d = github_repo();
    let c = cwd(&d);
    let arms = |n: u32| {
        format!(
            r##"*"user --jq"*) echo octocat; exit 0;;
*"--limit 1000"*) {big}; exit 0;;"##,
            big = prs_json(n),
        )
    };
    let full = Fake::new(&arms(1000));
    let g = lists::group(&full.gh(), &c, None, "waiting", 5000)
        .await
        .unwrap();
    assert!(g.more);
    assert!(matches!(g.items, lists::Items::Prs(ref v) if v.len() == 1000));

    let short = Fake::new(&arms(999));
    let g = lists::group(&short.gh(), &c, None, "waiting", 5000)
        .await
        .unwrap();
    assert!(!g.more);
}
