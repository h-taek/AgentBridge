use std::env::consts::EXE_SUFFIX;

use ergane_platform::testing::{Steps, write_fake};

use super::*;
use crate::{HomeEnv, StartOptions};

struct Fx {
    home: tempfile::TempDir,
    core: Core,
}

impl Fx {
    /// 색인 프로세스 대신 `steps`를 하는 가짜를 띄우는 core.
    async fn new(steps: impl FnOnce(&str, &dyn Fn(Steps))) -> Fx {
        let home = tempfile::Builder::new()
            .prefix("ab")
            .tempdir_in(ergane_platform::testing::short_tmp())
            .unwrap();
        let exe = home.path().join(format!("indexer{EXE_SUFFIX}"));
        steps(home.path().to_str().unwrap(), &|s| write_fake(&exe, s));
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
    let fx = Fx::new(|home, write| write(&[&["indexer", home]])).await;
    assert_eq!(fx.index().await, Ok(()));
    assert_eq!(fx.read("runs"), "run\nrun\nrun\n");

    let begin = r#"{"begin":"one"}"#;
    let fx = Fx::new(|_, write| write(&[&["out", begin], &["exit", "9"]])).await;
    assert!(matches!(fx.index().await, Err(Stop::Failed(_))));
}

// 잡는 결함: 도는 중에 끄거나 core가 내려가도 색인 프로세스가 계속 돈다.
#[tokio::test]
async fn turning_off_stops_a_running_index() {
    let fx = Fx::new(|home, write| {
        write(&[&["pid", &format!("{home}/pid")], &["sleep", "60000"]]);
    })
    .await;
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
    let pid = fx.read("pid").parse().unwrap();
    assert!(
        !ergane_platform::process::alive(pid),
        "색인 프로세스가 남아 있다"
    );
    assert_eq!(fx.index().await, Err(Stop::Off));
}
