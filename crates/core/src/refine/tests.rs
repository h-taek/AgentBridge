use std::sync::Arc;

use crate::contracts::fake::FakeUsageView;
use crate::paths::{HomeEnv, Paths};
use crate::server::conn::ConnShared;

use super::*;

struct FakeRunner<'a>(&'a [(Harness, Result<&'static str, RefineOutcome>)]);

impl Runner for FakeRunner<'_> {
    fn run<'a>(
        &'a self,
        _core: &'a Core,
        harness: Harness,
        _cwd: &'a Path,
        _prompt: &'a str,
    ) -> BoxFuture<'a, Result<String, RefineOutcome>> {
        Box::pin(async move {
            self.0
                .iter()
                .find(|(cli, _)| *cli == harness)
                .expect("unexpected candidate")
                .1
                .map(str::to_owned)
        })
    }
}

fn priority() -> SettingsValues {
    SettingsValues {
        refine_policy: RefinePolicy::Priority,
        ..SettingsValues::default()
    }
}

async fn watch_workspace(core: &Core) -> Arc<ConnShared> {
    let conn = Arc::new(ConnShared::new(1));
    let host = core.attach_host(None, conn.clone()).unwrap();
    core.set_host_workspaces(&host, vec!["w".into()]).await;
    conn
}

async fn next_notice(conn: &ConnShared) -> Value {
    let line = tokio::time::timeout(Duration::from_secs(2), conn.outbox.next())
        .await
        .unwrap()
        .unwrap();
    conn.outbox.done_writing(line.len());
    let event: Value = serde_json::from_slice(&line).unwrap();
    assert_eq!(event["method"], "notice");
    event["params"].clone()
}

#[tokio::test]
async fn falls_back_after_quota_and_invalid_ir() {
    let dir = tempfile::tempdir().unwrap();
    let home = HomeEnv::isolated(dir.path());
    let core = Core::new(
        home.clone(),
        Paths::new(&home, false),
        "test".into(),
        Default::default(),
        Duration::from_secs(5),
        Registry::new(),
    );
    let conn = watch_workspace(&core).await;
    let runner = FakeRunner(&[
        (Harness::Agy, Err(RefineOutcome::Quota)),
        (Harness::Codex, Ok("not JSON")),
        (Harness::Claude, Ok(r#"{"intent":{"goal":"recovered"}} "#)),
    ]);
    let (result, body) = dispatch(
        &runner,
        Dispatch {
            core: &core,
            workspace: "w",
            cwd: dir.path(),
            prompt: "summarize",
            settings: &priority(),
            trigger: Harness::Codex,
        },
    )
    .await;
    assert_eq!(result.outcome, RefineOutcome::Success);
    assert_eq!(result.harness, Some(Harness::Claude));
    let quota = next_notice(&conn).await;
    assert_eq!(quota["kind"], "refine-fallback");
    assert_eq!(quota["harness"], "codex");
    assert!(quota["message"].as_str().unwrap().contains("사용량 한도"));
    let invalid_ir = next_notice(&conn).await;
    assert_eq!(invalid_ir["kind"], "refine-fallback");
    assert_eq!(invalid_ir["harness"], "claude");
    assert!(
        invalid_ir["message"]
            .as_str()
            .unwrap()
            .contains("사용자 토큰")
    );
    assert_eq!(
        body.unwrap()
            .assemble("w", "/project", Harness::Claude, None, "now")
            .intent
            .goal,
        "recovered"
    );
}

#[tokio::test]
async fn exhausted_candidates_never_execute() {
    let dir = tempfile::tempdir().unwrap();
    let home = HomeEnv::isolated(dir.path());
    let mut registry = Registry::new();
    let usage = Arc::new(FakeUsageView::default());
    usage
        .exhausted
        .lock()
        .unwrap()
        .extend([Harness::Agy, Harness::Codex, Harness::Claude]);
    registry.provide_usage_view(usage);
    let core = Core::new(
        home.clone(),
        Paths::new(&home, false),
        "test".into(),
        Default::default(),
        Duration::from_secs(5),
        registry,
    );
    let conn = watch_workspace(&core).await;
    let (result, body) = dispatch(
        &FakeRunner(&[]),
        Dispatch {
            core: &core,
            workspace: "w",
            cwd: dir.path(),
            prompt: "summarize",
            settings: &priority(),
            trigger: Harness::Codex,
        },
    )
    .await;
    assert_eq!(result.outcome, RefineOutcome::NoCandidate);
    assert_eq!(result.harness, None);
    assert!(body.is_none());
    assert_eq!(next_notice(&conn).await["kind"], "refine-no-candidate");
}

#[test]
fn version_change_rebuilds_readonly_box_without_touching_symlink_target() {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().unwrap();
    let home_env = HomeEnv::isolated(dir.path());
    let paths = Paths::new(&home_env, true);
    let executable = dir.path().join("bin");
    fs::write(&executable, b"first").unwrap();
    let codex = home_env.codex_dir();
    fs::create_dir_all(&codex).unwrap();
    let auth = codex.join("auth.json");
    fs::write(&auth, b"dummy").unwrap();
    fs::set_permissions(&auth, fs::Permissions::from_mode(0o400)).unwrap();

    let (key, box_dir) = home::prepare(&home_env, &paths, Harness::Codex, &executable)
        .unwrap()
        .unwrap();
    assert_eq!(key, "CODEX_HOME");
    assert_eq!(fs::read_link(box_dir.join("auth.json")).unwrap(), auth);
    assert_eq!(
        fs::read_to_string(box_dir.join("config.toml")).unwrap(),
        "[features]\nsuppress_unstable_features_warning = true\n"
    );
    assert!(!box_dir.join(".tmp/plugins").exists());

    let readonly = box_dir.join("readonly");
    fs::create_dir(&readonly).unwrap();
    fs::write(readonly.join("old"), b"old").unwrap();
    fs::set_permissions(&readonly, fs::Permissions::from_mode(0o500)).unwrap();
    home::prepare(&home_env, &paths, Harness::Codex, &executable).unwrap();
    assert!(readonly.join("old").is_file());

    fs::write(&executable, b"second").unwrap();
    home::prepare(&home_env, &paths, Harness::Codex, &executable).unwrap();
    assert!(!readonly.exists());
    assert_eq!(fs::read_link(box_dir.join("auth.json")).unwrap(), auth);
    assert_eq!(fs::read(&auth).unwrap(), b"dummy");
    assert_eq!(
        fs::metadata(auth).unwrap().permissions().mode() & 0o777,
        0o400
    );
}

#[test]
fn agy_seeds_onboarding_in_the_box_with_shared_macos_services() {
    let dir = tempfile::tempdir().unwrap();
    let home_env = HomeEnv::isolated(dir.path());
    let paths = Paths::new(&home_env, false);
    let executable = dir.path().join("bin");
    std::fs::write(&executable, b"fake").unwrap();
    let (key, box_dir) = home::prepare(&home_env, &paths, Harness::Agy, &executable)
        .unwrap()
        .unwrap();
    assert_eq!(key, "HOME");
    for rel in [
        "Library/Keychains",
        "Library/Caches",
        ".gemini/antigravity-cli/bin",
    ] {
        assert_eq!(
            std::fs::read_link(box_dir.join(rel)).unwrap(),
            dir.path().join(rel)
        );
    }
    let marker: Value = serde_json::from_slice(
        &std::fs::read(box_dir.join(".gemini/antigravity-cli/cache/onboarding.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(marker["onboardingComplete"], true);
}
