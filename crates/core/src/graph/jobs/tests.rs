use std::os::unix::fs::PermissionsExt;

use super::*;
use crate::{HomeEnv, StartOptions};

struct Fx {
    home: tempfile::TempDir,
    core: Core,
}

impl Fx {
    /// 색인 프로세스 대신 `script`를 띄우는 core.
    async fn new(script: &str) -> Fx {
        let home = tempfile::Builder::new()
            .prefix("ab")
            .tempdir_in("/tmp")
            .unwrap();
        let exe = home.path().join("indexer");
        std::fs::write(
            &exe,
            format!("#!/bin/sh\ncd '{}'\n{script}", home.path().display()),
        )
        .unwrap();
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
        let mut env = crate::test_env();
        env.insert(INDEXER_ENV.to_owned(), exe.display().to_string());
        let opts = StartOptions::with_env(HomeEnv::isolated(home.path()), false, env);
        let core = crate::start(opts).await.unwrap();
        Fx { home, core }
    }

    async fn index(&self) -> Result<(), Stop> {
        let t = Target {
            ws: "w".to_owned(),
            root: self.home.path().to_owned(),
            db: self.home.path().join("x.sqlite"),
            from: None,
        };
        let done = self.core.graph().request(&self.core, t, false);
        tokio::time::timeout(Duration::from_secs(20), done)
            .await
            .expect("색인이 끝나지 않는다")
            .unwrap()
    }

    fn read(&self, name: &str) -> String {
        std::fs::read_to_string(self.home.path().join(name)).unwrap_or_default()
    }
}

// 잡는 결함: 한 파일이 색인 프로세스를 중단시키면 색인 전체가 실패하거나, 같은 파일에서 끝없이 다시 뜬다.
#[tokio::test]
async fn files_that_crash_the_indexer_are_skipped() {
    let fx = Fx::new(
        r#"echo run >> runs
for f in one two; do
  echo "{\"begin\":\"$f\"}"
  case "$*" in *"--skip $f"*) ;; *) kill -9 $$ ;; esac
  echo "{\"end\":\"$f\"}"
done
"#,
    )
    .await;
    assert_eq!(fx.index().await, Ok(()));
    assert_eq!(fx.read("runs"), "run\nrun\nrun\n");

    let fx = Fx::new("echo '{\"begin\":\"one\"}'\nkill -9 $$\n").await;
    assert!(matches!(fx.index().await, Err(Stop::Failed(_))));
}

// 잡는 결함: 도는 중에 끄거나 core가 내려가도 색인 프로세스가 계속 돈다.
#[tokio::test]
async fn turning_off_stops_a_running_index() {
    let fx = Fx::new("echo $$ > pid.tmp\nmv pid.tmp pid\nexec sleep 60\n").await;
    let stop = async {
        while fx.read("pid").is_empty() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let settings = fx.core.paths().settings_json();
        std::fs::write(settings, r#"{"codeGraph.enabled":false}"#).unwrap();
        crate::settings::reload(&fx.core).await;
    };
    let (done, ()) = tokio::join!(fx.index(), stop);
    assert_eq!(done, Err(Stop::Off));
    let pid: i32 = fx.read("pid").trim().parse().unwrap();
    assert_eq!(
        unsafe { libc::kill(pid, 0) },
        -1,
        "색인 프로세스가 남아 있다"
    );
    assert_eq!(fx.index().await, Err(Stop::Off));
}
