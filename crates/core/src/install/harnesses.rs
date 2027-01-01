//! `install.harnesses`: 하니스(claude·codex·agy·opencode·hermes)마다 실행 파일 경로·버전과 로그인 여부(spec/03 5.3절).
//!
//! 읽기만 한다. 경로는 로그인 셸에서 찾고(`env_probe::resolve`), 버전은 그 실행 파일의 `--version`(시한 안), 로그인 여부는
//! 사용량 조회가 읽는 인증 정보가 있는지다(네트워크 요청 없음).

use std::time::Duration;

use ergane_platform::env::Program;

use tokio::process::Command;

use crate::env_probe::{self, ShellEnv};
use crate::harness::Harness;
use crate::paths::HomeEnv;
use crate::proc;
use crate::protocol::{HarnessInstallInfo, InstallHarnessesResult};
use crate::usage;

/// `--version` 조회 시한.
const VERSION_LIMIT: Duration = Duration::from_secs(5);

/// 실행 파일 `--version` 출력의 첫 줄(앞뒤 공백 제거, 빈 줄은 건너뛴다). 실행하지 못했거나 실패로 끝났거나 시한을 넘기면 `None`.
async fn probe_version(exe: &Program, env: &ShellEnv, limit: Duration) -> Option<String> {
    let mut command = Command::from(exe.command());
    command.arg("--version").env_clear().envs(env);
    let out = proc::capture(&mut command, limit).await.ok()?;
    if !out.status.success() {
        return None;
    }
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .map(str::to_owned)
}

/// 하니스 하나의 상태. `path`는 찾은 실행 파일(못 찾았으면 `None`이고 버전도 없다).
async fn info(
    harness: Harness,
    program: Option<Program>,
    env: &ShellEnv,
    home: &HomeEnv,
    limit: Duration,
) -> HarnessInstallInfo {
    let (version, logged_in) = tokio::join!(
        async {
            match &program {
                Some(p) => probe_version(p, env, limit).await,
                None => None,
            }
        },
        usage::has_credentials(harness, home)
    );
    HarnessInstallInfo {
        harness,
        path: program.map(|p| ergane_platform::path::stored(&p.exe)),
        version,
        logged_in,
    }
}

/// 모두를 `Harness::ALL` 순서로 한꺼번에 조사한다.
pub(super) async fn all(home: &HomeEnv) -> InstallHarnessesResult {
    let env = env_probe::shell_env().await;
    let one = |harness: Harness| {
        let env = &env;
        async move {
            let program = env_probe::resolve(harness).await;
            info(harness, program, env, home, VERSION_LIMIT).await
        }
    };
    let [a, b, c, d, e] = Harness::ALL;
    let (a, b, c, d, e) = tokio::join!(one(a), one(b), one(c), one(d), one(e));
    InstallHarnessesResult {
        harnesses: vec![a, b, c, d, e],
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;
    use std::path::Path;

    use super::*;

    fn script(dir: &Path, name: &str, body: &str) -> Program {
        let p = dir.join(name);
        std::fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        p.into()
    }

    // 잡는 결함: 실행 파일이 없는 하니스에 경로·버전이 실리거나, 인증 정보 유무와 다른 로그인 여부가 나간다(설정 화면이 설치·로그인
    // 안내를 잘못 보인다).
    #[tokio::test]
    async fn missing_executable_has_no_path_or_version_and_login_follows_credentials() {
        let tmp = tempfile::tempdir().unwrap();
        let home = HomeEnv::isolated(tmp.path());
        let env = ShellEnv::new();
        let none = info(Harness::Codex, None, &env, &home, VERSION_LIMIT).await;
        assert_eq!(
            none,
            HarnessInstallInfo {
                harness: Harness::Codex,
                path: None,
                version: None,
                logged_in: false,
            }
        );

        std::fs::create_dir_all(home.codex_dir()).unwrap();
        std::fs::write(
            home.codex_dir().join("auth.json"),
            r#"{"tokens":{"access_token":"a"}}"#,
        )
        .unwrap();
        assert!(
            info(Harness::Codex, None, &env, &home, VERSION_LIMIT)
                .await
                .logged_in
        );
    }

    // 잡는 결함: 버전이 첫 줄이 아니라 출력 전체로 나가거나, 실패·시한 초과한 실행의 출력이 버전으로 나간다.
    #[tokio::test]
    async fn version_is_first_line_and_absent_when_the_run_fails_or_hangs() {
        let tmp = tempfile::tempdir().unwrap();
        let env = ShellEnv::new();
        let ok = script(
            tmp.path(),
            "ok",
            "printf '\\n  1.2.3 (build x)\\nsecond\\n'",
        );
        let failing = script(tmp.path(), "failing", "echo 9.9.9; exit 1");
        let hanging = script(tmp.path(), "hanging", "exec sleep 120");
        // 끝나는 실행은 시한을 넉넉히 줘 CPU가 바쁜 기계에서 셸을 띄우는 데 걸린 시간에 흔들리지 않게 한다. 시한은 멈춘 실행에만 짧게 건다.
        let generous = Duration::from_secs(30);
        assert_eq!(
            probe_version(&ok, &env, generous).await.as_deref(),
            Some("1.2.3 (build x)")
        );
        assert_eq!(probe_version(&failing, &env, generous).await, None);
        let started = std::time::Instant::now();
        assert_eq!(
            probe_version(&hanging, &env, Duration::from_millis(300)).await,
            None
        );
        // 시한에서 끊었지 멈춘 실행(120초)이 끝나기를 기다리지 않았다.
        assert!(started.elapsed() < Duration::from_secs(60));
    }
}
