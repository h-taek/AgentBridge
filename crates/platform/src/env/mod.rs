//! 사용자의 실행 환경과 실행 파일 찾기(spec/03 15.4절).
//!
//! 화면에서 띄운 앱과 core는 사용자가 터미널에서 보는 `PATH`를 물려받지 못한다. 그래서 사용자의 환경을 운영체제에서 다시 읽는다.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};

use tokio::sync::Mutex;

use crate::process::{Launch, Prepare};

#[cfg_attr(windows, path = "win.rs")]
#[cfg_attr(not(windows), path = "mac.rs")]
mod imp;
#[cfg(any(windows, test))]
mod shim;

/// 환경 변수. Windows는 이름의 대소문자를 가리지 않으므로 모두 대문자로 담는다(`PATH`).
pub type Env = BTreeMap<String, String>;

/// 홈 폴더를 담는 환경 변수.
pub const HOME_VAR: &str = imp::HOME_VAR;

/// 읽기의 한도.
const LIMIT: Duration = Duration::from_secs(5);
/// 읽은 환경을 다시 쓰는 시간. 셸 설정이나 `PATH`를 바꾸면 이 뒤에 반영된다.
const REUSE_FOR: Duration = Duration::from_secs(60);

static CACHE: LazyLock<Cache> = LazyLock::new(Cache::default);

/// 사용자의 환경. macOS는 로그인 셸(`$SHELL -i -l -c env`), Windows는 레지스트리의 시스템 · 사용자 환경이다. 읽지 못하거나 `PATH`가
/// 없으면 이 프로세스의 환경을 주고, 다음에 부를 때 다시 읽는다.
pub async fn user_env() -> Arc<Env> {
    CACHE.get(Instant::now, || imp::read(LIMIT)).await
}

/// 읽은 환경과 읽은 시각. 읽는 동안 들어온 다른 호출은 기다렸다가 같은 결과를 받는다.
#[derive(Default)]
struct Cache {
    entry: Mutex<Option<(Instant, Arc<Env>)>>,
}

impl Cache {
    async fn get<Fut: Future<Output = Option<Env>>>(
        &self,
        now: impl Fn() -> Instant,
        read: impl FnOnce() -> Fut,
    ) -> Arc<Env> {
        let mut entry = self.entry.lock().await;
        if let Some((at, env)) = entry.as_ref()
            && now().saturating_duration_since(*at) < REUSE_FOR
        {
            return Arc::clone(env);
        }
        // 0으로 끝나도 환경이 아닐 수 있다(셸 시작 파일이 `env`를 가로채거나 배너만 찍는 경우). 실패한 결과를 담아 두면 나아진
        // 뒤에도 한참 `PATH` 없이 지낸다.
        let read = read()
            .await
            .filter(|env| env.get("PATH").is_some_and(|path| !path.is_empty()));
        let Some(env) = read else {
            *entry = None;
            tracing::warn!("사용자의 환경을 읽지 못해 이 프로세스의 환경을 쓴다");
            return Arc::new(process_env(std::env::vars_os()));
        };
        let env = Arc::new(env);
        *entry = Some((now(), Arc::clone(&env)));
        env
    }
}

/// 값이 UTF-8이 아닌 변수가 있어도 패닉하지 않게 깨진 글자를 바꿔 읽는다.
fn process_env(vars: impl Iterator<Item = (OsString, OsString)>) -> Env {
    vars.map(|(key, value)| {
        (
            imp::key(&key.to_string_lossy()),
            value.to_string_lossy().into_owned(),
        )
    })
    .collect()
}

/// 바로 띄울 수 있는 실행 파일과, 그 앞에 먼저 줄 인자. Windows의 `.cmd` 껍데기가 `node <js>`를 부르면 `exe`는 node이고 `lead`에 js가
/// 있다.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Program {
    pub exe: PathBuf,
    pub lead: Vec<String>,
}

impl Program {
    /// `lead`까지 건 명령. 나머지 인자와 환경은 부르는 쪽이 더한다.
    pub fn command(&self) -> std::process::Command {
        let mut command = std::process::Command::new(&self.exe);
        command.args(&self.lead).prepare(Launch::Child);
        command
    }
}

impl From<PathBuf> for Program {
    fn from(exe: PathBuf) -> Program {
        Program { exe, lead: vec![] }
    }
}

/// `env`의 `PATH`에서 앞 폴더부터 실행 파일을 찾는다.
pub fn find(name: &str, env: &Env) -> Option<Program> {
    let path = env.get("PATH").map_or("", String::as_str);
    Some(resolve(&imp::find(name, path, env)?, env))
}

/// 이미 아는 실행 파일을 바로 띄울 수 있는 모양으로. 풀 것이 없거나 풀지 못하면 그대로다.
pub fn resolve(file: &Path, env: &Env) -> Program {
    imp::resolve(file, env)
}

/// 사용자의 홈 폴더.
pub fn home() -> Option<PathBuf> {
    std::env::var_os(HOME_VAR)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

/// `home`을 홈으로 삼아 띄울 자식에 얹을 환경 변수(개발 HOME). 홈 아래에 두는 앱 데이터 폴더까지 옮긴다.
pub fn isolated(home: &Path) -> Vec<(&'static str, PathBuf)> {
    imp::isolated(home)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    fn env_of(n: u32) -> Env {
        Env::from([("PATH".into(), n.to_string())])
    }

    // 잡는 결함: 환경을 60초 안에 매번 다시 읽어 도구 실행마다 셸을 띄우거나, 60초가 지나도 옛 PATH를 계속 쓴다.
    #[tokio::test]
    async fn environment_is_reused_for_sixty_seconds_then_read_again() {
        let cache = Cache::default();
        let base = Instant::now();
        let reads = AtomicU32::new(0);
        let read = || async { Some(env_of(reads.fetch_add(1, Ordering::SeqCst))) };
        for (secs, want) in [(0, 0), (59, 0), (61, 1)] {
            let env = cache.get(|| base + Duration::from_secs(secs), read).await;
            assert_eq!(*env, env_of(want), "{secs}초");
        }
    }

    // 잡는 결함: 읽기 실패를 60초 담아 두어, 나아진 뒤에도 한참 도구와 하니스를 못 찾는다. PATH 없는 출력(배너뿐)을 환경으로 받는다.
    #[tokio::test]
    async fn a_failed_read_gives_the_process_environment_and_is_read_again() {
        let cache = Cache::default();
        let own = process_env(std::env::vars_os());
        for bad in [
            None,
            Some(Env::new()),
            Some(Env::from([("PATH".into(), String::new())])),
        ] {
            assert_eq!(*cache.get(Instant::now, || async { bad }).await, own);
        }
        let env = cache.get(Instant::now, || async { Some(env_of(7)) }).await;
        assert_eq!(*env, env_of(7));
    }
}
