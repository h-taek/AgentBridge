use std::fs;
use std::io::{self, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use serde_json::Value;

use crate::fsutil::atomic_write;
use crate::harness::Harness;
use crate::paths::{HomeEnv, Paths};

/// 요약은 글만 정리한다. 코딩용 시스템 프롬프트·도구·프로젝트 지시를 빼 입력을 줄인다.
const CODEX_CONFIG: &str = r#"model_instructions_file = "instructions.md"
project_doc_max_bytes = 0
web_search = "disabled"
include_permissions_instructions = false
include_apps_instructions = false
include_environment_context = false

[agents]
enabled = false

[features]
apps = false
browser_use = false
computer_use = false
goals = false
image_generation = false
plugins = false
shell_tool = false
tool_suggest = false
unified_exec = false

[skills]
include_instructions = false
"#;
/// 접근 토큰의 만료가 이 안이면 사본을 만들기 전에 갱신한다. codex가 스스로 갱신하기 시작하는 때다.
const RENEW_BEFORE: Duration = Duration::from_secs(5 * 60);
const AGY_ONBOARDING: &str = r#"{"consumerOnboardingComplete":true,"enterpriseOnboardingComplete":false,"onboardingComplete":true}"#;

pub(super) fn prepare(
    home: &HomeEnv,
    paths: &Paths,
    harness: Harness,
    executable: &Path,
) -> io::Result<Option<(&'static str, PathBuf)>> {
    if harness == Harness::Claude || harness.uses_server() {
        return Ok(None);
    }

    let dir = paths.cli_home(harness);
    let version = dir.join(".ab-version");
    let meta = fs::metadata(executable)?;
    let millis = meta
        .modified()?
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| duration.as_millis());
    let token = format!("{}:{millis}", meta.len());
    let stale = match fs::symlink_metadata(&dir) {
        Ok(meta) if meta.is_dir() => {
            // 사용자의 폴더면 다시 만들지도 설정을 덮어쓰지도 않는다.
            if harness == Harness::Codex && is_user_codex_home(home, &dir) {
                return Err(io::Error::other("요약 박스가 사용자의 codex 홈이다"));
            }
            fs::read_to_string(&version).ok().as_deref() != Some(&token)
                || old_links(harness).iter().any(|rel| {
                    fs::symlink_metadata(dir.join(rel)).is_ok_and(|meta| meta.is_symlink())
                })
        }
        Ok(_) => true,
        Err(err) if err.kind() == io::ErrorKind::NotFound => true,
        Err(err) => return Err(err),
    };
    if stale {
        remove_box(&dir)?;
    }

    let key = match harness {
        Harness::Agy => {
            let keychains = "Library/Keychains";
            link_once(&home.home.join(keychains), &dir.join(keychains))?;
            seed(
                &dir.join(".gemini/antigravity-cli/cache/onboarding.json"),
                AGY_ONBOARDING,
            )?;
            "HOME"
        }
        Harness::Codex => {
            // 이미 있는 박스에도 지금 설정이 들어가게 매번 쓴다.
            atomic_write(&dir.join("config.toml"), CODEX_CONFIG.as_bytes())?;
            atomic_write(
                &dir.join("instructions.md"),
                super::SYSTEM_PROMPT.as_bytes(),
            )?;
            "CODEX_HOME"
        }
        Harness::Claude | Harness::Opencode | Harness::Hermes => {
            unreachable!("격리 HOME을 쓰지 않는다")
        }
    };
    if stale {
        atomic_write(&version, token.as_bytes())?;
    }
    Ok(Some((key, dir)))
}

/// 옛 판이 박스에 만든 링크. 남아 있으면 `.ab-version`이 맞아도 박스를 다시 만든다.
fn old_links(harness: Harness) -> &'static [&'static str] {
    match harness {
        Harness::Agy => &["Library/Caches", ".gemini/antigravity-cli/bin"],
        Harness::Codex => &["auth.json"],
        Harness::Claude | Harness::Opencode | Harness::Hermes => &[],
    }
}

/// 지금 박스에 놓인 로그인 사본의 수. core는 내려가기 전에 이것이 0이 되기를 기다린다.
static COPIES: AtomicUsize = AtomicUsize::new(0);

pub(super) fn copies() -> usize {
    COPIES.load(Ordering::SeqCst)
}

/// 박스가 사용자의 codex 홈과 같은 폴더인가(`CODEX_HOME`이 박스이거나 `~/.codex`가 박스로 이어진 경우).
fn is_user_codex_home(home: &HomeEnv, dir: &Path) -> bool {
    match (fs::metadata(dir), fs::metadata(home.codex_dir())) {
        (Ok(a), Ok(b)) => (a.dev(), a.ino()) == (b.dev(), b.ino()),
        _ => false,
    }
}

/// 그 안의 로그인 파일을 쓰고 지워도 되는 박스인가. 링크가 아닌 폴더이고 사용자의 codex 홈이 아니어야 한다.
fn is_own_box(home: &HomeEnv, dir: &Path) -> bool {
    fs::symlink_metadata(dir).is_ok_and(|meta| meta.is_dir()) && !is_user_codex_home(home, dir)
}

/// 박스의 로그인 사본을 지운다. 우리 박스가 아니면 아무것도 지우지 않는다.
fn remove_login_copy(home: &HomeEnv, dir: &Path) {
    if !is_own_box(home, dir) {
        tracing::warn!("요약 박스가 링크이거나 사용자의 codex 홈이라 auth.json을 지우지 않는다");
        return;
    }
    if let Err(err) = fs::remove_file(dir.join("auth.json"))
        && err.kind() != io::ErrorKind::NotFound
    {
        tracing::warn!(%err, "codex 로그인 사본을 지우지 못했다");
    }
}

/// 박스에 둘 codex 로그인 사본의 자리. 만들면 수를 올리고, 떨어지면 사본을 지우고 수를 내린다. 닫힘을 확인하기 전에 만들어야
/// 종료 대기가 이 사본을 놓치지 않는다.
pub(super) struct LoginCopy {
    home: HomeEnv,
    dir: PathBuf,
}

impl LoginCopy {
    pub(super) fn reserve(home: &HomeEnv, dir: &Path) -> LoginCopy {
        COPIES.fetch_add(1, Ordering::SeqCst);
        LoginCopy {
            home: home.clone(),
            dir: dir.to_owned(),
        }
    }

    /// 사용자의 `auth.json`에서 리프레시 토큰을 비운 사본을 박스에 쓴다(spec/03 8.5절). 사용자의 것이 없거나 JSON이
    /// 아니면 쓰지 않는다(하니스가 로그인 오류로 끝난다).
    pub(super) fn write(&self) -> io::Result<()> {
        if !is_own_box(&self.home, &self.dir) {
            return Err(io::Error::other(
                "요약 박스가 링크이거나 사용자의 codex 홈이다",
            ));
        }
        let path = self.dir.join("auth.json");
        // 남은 사본이나 옛 링크를 먼저 걷는다. 링크를 따라가 사용자의 파일에 쓰지 않는다.
        if present(&path)? {
            fs::remove_file(&path)?;
        }
        let Some(mut login) = read_login(&self.home) else {
            return Ok(());
        };
        if let Some(tokens) = login.get_mut("tokens").and_then(Value::as_object_mut) {
            tokens.insert("refresh_token".into(), "".into());
        }
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)?;
        file.write_all(login.to_string().as_bytes())
    }
}

impl Drop for LoginCopy {
    fn drop(&mut self) {
        remove_login_copy(&self.home, &self.dir);
        COPIES.fetch_sub(1, Ordering::SeqCst);
    }
}

fn read_login(home: &HomeEnv) -> Option<Value> {
    serde_json::from_slice(&fs::read(home.codex_dir().join("auth.json")).ok()?).ok()
}

/// 사용자의 접근 토큰이 곧 만료되는가(JWT `exp`). 읽을 수 없으면 거짓이다.
pub(super) fn login_expiring(home: &HomeEnv) -> bool {
    let expires_at = || {
        let login = read_login(home)?;
        let claims = login["tokens"]["access_token"]
            .as_str()?
            .split('.')
            .nth(1)?;
        let claims = URL_SAFE_NO_PAD.decode(claims).ok()?;
        serde_json::from_slice::<Value>(&claims).ok()?["exp"].as_u64()
    };
    let soon = SystemTime::now() + RENEW_BEFORE;
    expires_at()
        .and_then(|at| UNIX_EPOCH.checked_add(Duration::from_secs(at)))
        .is_some_and(|at| at <= soon)
}

/// 앞 core가 요약 도중 꺼져 남긴 사본을 지운다. 옛 링크는 두고 다음 요약이 박스를 다시 만든다.
///
/// 우리 사본은 리프레시 토큰이 비었고(API 키 로그인은 `tokens`가 없다), 쓰다 끊기면 JSON이 아니다. 리프레시 토큰이 남은
/// 파일과 읽지 못한 파일은 우리가 만든 것인지 몰라 둔다.
pub(super) fn sweep_login_copy(home: &HomeEnv, paths: &Paths) {
    let dir = paths.cli_home(Harness::Codex);
    let path = dir.join("auth.json");
    if !fs::symlink_metadata(&path).is_ok_and(|meta| meta.is_file()) {
        return;
    }
    // 읽기 전에 거른다. 링크나 사용자의 codex 홈이면 그 안의 사용자 로그인 파일을 읽지 않고 경고만 남긴다.
    if !is_own_box(home, &dir) {
        remove_login_copy(home, &dir);
        return;
    }
    let bytes = match fs::read(&path) {
        Ok(bytes) => bytes,
        Err(err) => {
            tracing::warn!(%err, "요약 박스의 auth.json을 읽지 못해 두었다");
            return;
        }
    };
    let refreshes = serde_json::from_slice::<Value>(&bytes).is_ok_and(|login| {
        login["tokens"]["refresh_token"]
            .as_str()
            .is_some_and(|token| !token.is_empty())
    });
    if refreshes {
        tracing::warn!("요약 박스의 auth.json에 리프레시 토큰이 있어 우리 사본이 아니라 두었다");
    } else {
        remove_login_copy(home, &dir);
    }
}

fn present(path: &Path) -> io::Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(err) => Err(err),
    }
}

fn seed(path: &Path, text: &str) -> io::Result<()> {
    if !present(path)? {
        atomic_write(path, text.as_bytes())?;
    }
    Ok(())
}

fn link_once(target: &Path, path: &Path) -> io::Result<()> {
    if !present(path)? {
        fs::create_dir_all(path.parent().expect("box link parent"))?;
        symlink(target, path)?;
    }
    Ok(())
}

fn make_writable(path: &Path, meta: &fs::Metadata) -> io::Result<()> {
    if meta.file_type().is_symlink() {
        return Ok(());
    }
    let mode = meta.permissions().mode();
    if mode & 0o200 == 0 {
        fs::set_permissions(path, fs::Permissions::from_mode(mode | 0o200))?;
    }
    if meta.is_dir() {
        for entry in fs::read_dir(path)? {
            let entry = entry?;
            make_writable(&entry.path(), &fs::symlink_metadata(entry.path())?)?;
        }
    }
    Ok(())
}

fn remove_box(path: &Path) -> io::Result<()> {
    let meta = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(err) => return Err(err),
    };
    if !meta.is_dir() {
        return fs::remove_file(path);
    }

    make_writable(path, &meta)?;
    for _ in 0..5 {
        match fs::remove_dir_all(path) {
            Err(err) if err.kind() == io::ErrorKind::DirectoryNotEmpty => {
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            result => return result,
        }
    }
    fs::remove_dir_all(path)
}
