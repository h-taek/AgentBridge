//! 실행 파일 정식 위치 설치, 하니스 전역 훅·스킬·허용 규칙 설치와 제거, 옛 훅 정리, 설치 상태 조회,
//! 훅 상태와 `hooks.changed`, `install.*`, `hook-failed`·`codex-hooks-trust` 알림(spec/03 3.9·10·12절).

mod harnesses;
mod hermes;
mod hooks;
mod opencode;
mod skills;
mod state;
mod version;

use std::cmp::Ordering;
use std::fs::OpenOptions;
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering as AtomicOrdering};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::core::Core;
use crate::env_probe::{self, ShellEnv};
use crate::error::CoreError;
use crate::harness::Harness;
use crate::legacy::rename;
use crate::paths::{HomeEnv, Paths};
use crate::protocol::methods;
use crate::protocol::{Empty, InstallStatusResult, NoticeKind, notice_action_id};
use crate::registry::Registry;
use crate::single_instance::InstanceLock;
use crate::types::{HookIssue, HookIssueKind};

pub use hooks::{
    HookInstallReport, claude_allow_rule, cleanup_global_legacy_hooks, cleanup_legacy_hooks,
    codex_allow_rule_line, codex_config_toml_path, codex_rules_path, find_blocked_global_cli_dir,
    hook_command, hook_file_path, inspect_allow_rules, inspect_hooks, install_hooks,
    install_hooks_with_clock, is_claude_allow_rule_installed, is_codex_allow_rule_installed,
    is_codex_hooks_trusted, is_hook_installed, is_our_claude_hook_command,
    uninstall_hooks_and_rules,
};
pub use opencode::{server_plugin_path, tui_plugin_path};
pub use skills::{
    inspect_skills, install_skills, remove_legacy_skill, skill_file_path, skill_root_dir,
    uninstall_skills,
};
pub use state::{
    CODEX_HOOKS_TRUST_MESSAGE, clear_all_hook_issues_for_harness, clear_hook_issue,
    emit_codex_hooks_trust_once, hook_issues, record_hook_issue,
};
pub use version::{compare_versions, read_binary_version};

/// `ergane uninstall`의 결과. 실행 파일이 `lines`를 한 줄씩 표준 출력에 낸다.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct UninstallReport {
    pub lines: Vec<String>,
}

/// `ergane self-install`의 결과(spec/03 12.1절). 실행 파일이 `as_str()`을 표준 출력에 낸다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SelfInstallOutcome {
    /// 설치본이 없거나 옛 버전이라 덮었다.
    Installed,
    /// 설치본이 같은 버전이라 아무것도 하지 않았다.
    Unchanged,
    /// `core.lock`을 못 잡았다(core가 떠 있거나 다른 설치가 진행 중).
    CoreRunning,
    /// 설치본이 더 새 버전이다.
    NewerInstalled,
    /// 옛 익스텐션 창이 남아 있어 데이터를 옮기지 못했다(spec/03 12.3절).
    OldWindows,
}

impl SelfInstallOutcome {
    pub fn as_str(self) -> &'static str {
        match self {
            SelfInstallOutcome::Installed => "installed",
            SelfInstallOutcome::Unchanged => "unchanged",
            SelfInstallOutcome::CoreRunning => "core-running",
            SelfInstallOutcome::NewerInstalled => "newer-installed",
            SelfInstallOutcome::OldWindows => "old-windows",
        }
    }

    /// 실행 파일의 종료 코드. 설치본이 이 실행 파일과 같은 버전이 된 경우만 0이다.
    pub fn exit_code(self) -> i32 {
        match self {
            SelfInstallOutcome::Installed | SelfInstallOutcome::Unchanged => 0,
            SelfInstallOutcome::CoreRunning
            | SelfInstallOutcome::NewerInstalled
            | SelfInstallOutcome::OldWindows => 1,
        }
    }
}

/// core 없이 전역 훅·스킬·허용 규칙·codex 규칙 파일·`config.toml` 마커 블록을 걷는다(spec/03 12.2절, spec/02 4.5절).
pub fn uninstall(home: &HomeEnv) -> Result<UninstallReport, CoreError> {
    // Hermes 홈 목록은 훅을 걷을 때 지워져 스킬을 먼저 걷는다.
    let skills = uninstall_skills(home);
    let mut removed: Vec<PathBuf> = uninstall_hooks_and_rules(home)?;
    removed.extend(skills);

    if removed.is_empty() {
        return Ok(UninstallReport {
            lines: vec!["걷어낼 것이 없다. 전역에 깔린 우리 항목이 없다.".into()],
        });
    }

    let mut lines = Vec::with_capacity(removed.len() + 4);
    lines.push(format!("전역에서 {}개를 걷어냈다.", removed.len()));
    lines.push(String::new());
    for p in &removed {
        lines.push(format!("- {}", p.display()));
    }
    lines.push(String::new());
    lines.push("저장소(대화 기록과 지식)는 그대로 둔다.".into());
    Ok(UninstallReport { lines })
}

/// 하니스 전역 설정에서 옛 이름(AgentBridge)의 훅·규칙·스킬만 걷는다(spec/03 12.3절). 하나를 고치지 못해도 나머지를 걷고,
/// 고치지 못한 것과 사유를 돌려준다.
pub(crate) fn remove_old_names(home: &HomeEnv) -> Vec<String> {
    let (_, mut failures) = hooks::remove_hooks_and_rules(home, hooks::Which::Old);
    failures.extend(
        skills::remove_old_skills(home)
            .iter()
            .map(|p| format!("{}: 지우지 못했다", p.display())),
    );
    failures
}

fn unique_bin_tmp(installed: &Path) -> PathBuf {
    static SEQ: AtomicU64 = AtomicU64::new(1);
    let ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let n = SEQ.fetch_add(1, AtomicOrdering::Relaxed);
    let mut name = installed.file_name().unwrap_or_default().to_os_string();
    name.push(format!(".{}.{}.{}.tmp", std::process::id(), ms, n));
    installed.with_file_name(name)
}

fn copy_executable_atomically(src: &Path, dst: &Path) -> std::io::Result<()> {
    let parent = dst
        .parent()
        .ok_or_else(|| std::io::Error::other("부모 폴더가 없는 설치 경로다"))?;
    std::fs::create_dir_all(parent)?;
    let tmp = unique_bin_tmp(dst);
    let res = (|| {
        let mut reader = std::fs::File::open(src)?;
        let mut writer = OpenOptions::new().write(true).create_new(true).open(&tmp)?;
        std::io::copy(&mut reader, &mut writer)?;
        writer.flush()?;
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o755))?;
        writer.sync_all()?;
        drop(writer);
        std::fs::rename(&tmp, dst)
    })();
    if res.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    res
}

fn remove_legacy_binaries(home: &HomeEnv) {
    let root = home.installed_root();
    let bin = root.join("bin");
    for old in [
        bin.join("agentbridge.js"),
        bin.join("agentbridge-memory.js"),
    ] {
        let _ = std::fs::remove_file(old);
    }
    let dev_bin = root.join("dev-bin");
    if let Ok(meta) = std::fs::symlink_metadata(&dev_bin) {
        if meta.file_type().is_symlink() || meta.is_file() {
            let _ = std::fs::remove_file(&dev_bin);
        } else if meta.is_dir() {
            let _ = std::fs::remove_dir_all(&dev_bin);
        }
    }
}

/// `exe`(화면이 싣고 온 실행 파일)를 `~/ergane/bin/ergane`에 둔다(spec/03 12.1절).
pub fn self_install(home: &HomeEnv, exe: &Path) -> Result<SelfInstallOutcome, CoreError> {
    let self_ver = read_binary_version(exe)?;

    let paths = Paths::new(home, false);
    if rename::move_root(home)? == rename::MoveOutcome::OldWindows {
        return Ok(SelfInstallOutcome::OldWindows);
    }
    std::fs::create_dir_all(paths.root())?;
    let Some(lock) = InstanceLock::try_acquire(&paths.core_lock())? else {
        return Ok(SelfInstallOutcome::CoreRunning);
    };
    rename::finish_move(home)?;

    let installed = home.installed_exe();
    if std::fs::symlink_metadata(&installed).is_ok()
        && let Ok(installed_ver) = read_binary_version(&installed)
    {
        match compare_versions(&self_ver, &installed_ver) {
            Ordering::Equal => {
                lock.release();
                return Ok(SelfInstallOutcome::Unchanged);
            }
            Ordering::Less => {
                lock.release();
                return Ok(SelfInstallOutcome::NewerInstalled);
            }
            Ordering::Greater => {}
        }
    }

    copy_executable_atomically(exe, &installed)?;
    remove_legacy_binaries(home);
    lock.release();
    Ok(SelfInstallOutcome::Installed)
}

/// core 없이 디스크에서 설치 상태(`hooks`·`skills`·`allow_rules`·`cli_version`)를 읽는다.
pub fn inspect_status(home: &HomeEnv, issues: Vec<HookIssue>) -> InstallStatusResult {
    inspect_status_with(home, issues, true)
}

/// `with_version`이 거짓이면 `--version`을 부르지 않고 `cli_version`을 비운다(설치 전후 비교용).
fn inspect_status_with(
    home: &HomeEnv,
    issues: Vec<HookIssue>,
    with_version: bool,
) -> InstallStatusResult {
    let installed_exe = home.installed_exe();
    let cli_version = if with_version && std::fs::symlink_metadata(&installed_exe).is_ok() {
        read_binary_version(&installed_exe).ok()
    } else {
        None
    };
    InstallStatusResult {
        cli_path: installed_exe.to_string_lossy().into_owned(),
        cli_version,
        hooks: inspect_hooks(home),
        skills: inspect_skills(home),
        allow_rules: inspect_allow_rules(home),
        issues,
    }
}

/// 도는 core의 현재 설치 상태와 훅 문제 목록을 함께 돌려준다(`install.status`와 동일).
pub async fn status_snapshot(core: &Core) -> Result<InstallStatusResult, CoreError> {
    let home = core.home().clone();
    let issues = hook_issues(core);
    tokio::task::spawn_blocking(move || inspect_status(&home, issues))
        .await
        .map_err(|e| CoreError::failed(format!("설치 상태 조회가 멈췄다: {e}")))
}

/// 설치 전후 비교용 상태: 훅·스킬·규칙·오류 기록만 읽고 실행 파일은 부르지 않는다.
async fn observable_snapshot(core: &Core) -> Option<InstallStatusResult> {
    let home = core.home().clone();
    let issues = hook_issues(core);
    tokio::task::spawn_blocking(move || inspect_status_with(&home, issues, false))
        .await
        .ok()
}

/// 하니스 하나에 훅·규칙·스킬을 모두 설치한다(core 없는 동기 호출용).
pub fn install_harness(
    home: &HomeEnv,
    harness: Harness,
    coordinator: bool,
) -> Result<HookInstallReport, CoreError> {
    let report = install_hooks(home, harness)?;
    let _ = cleanup_global_legacy_hooks(home)?;
    install_skills(home, harness, coordinator)?;
    Ok(report)
}

/// 설치 전후의 관찰 가능한 상태(`install.status`와 같은 값)가 달라졌으면 `hooks.changed`를 낸다.
/// 오류 기록이 없던 최초 설치도 파일이 바뀌어 상태가 달라지므로 이벤트가 나간다.
fn emit_if_observable_state_changed(
    core: &Core,
    before: &Option<InstallStatusResult>,
    after: &Option<InstallStatusResult>,
) {
    if before != after {
        state::emit_hooks_changed(core);
    }
}

/// 설치 하나의 결과.
struct Installed {
    codex_untrusted: bool,
    /// 스킬 설치 실패. 훅 상태에는 남기지 않는다.
    skill_error: Option<String>,
    /// 떠 있는 하니스가 플러그인을 다시 읽어야 한다(hermes).
    reload: bool,
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, CoreError> + Send + 'static,
) -> Result<T, CoreError> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|e| CoreError::failed(format!("훅 설치 작업이 멈췄다: {e}")))?
}

/// 설치 하나를 돌리고 훅 상태와 알림을 맞춘다. 설치 잠금을 쥔 채 부른다.
async fn track(
    core: &Core,
    harness: Harness,
    work: impl Future<Output = Result<Installed, CoreError>>,
) -> bool {
    let before = observable_snapshot(core).await;
    let mut codex_untrusted = false;
    let mut reload = false;
    match work.await {
        Ok(done) => {
            state::remove_issue_quiet(core, harness, HookIssueKind::Install);
            if let Some(err) = done.skill_error {
                tracing::warn!(%harness, "스킬 설치 실패: {err}");
            }
            codex_untrusted = done.codex_untrusted;
            reload = done.reload;
        }
        Err(e) => {
            tracing::warn!(%harness, "훅 설치 실패: {e}");
            state::set_issue_quiet(core, harness, HookIssueKind::Install, e.message, e.text);
        }
    }
    let after = observable_snapshot(core).await;
    emit_if_observable_state_changed(core, &before, &after);
    state::sync_hook_failed_notice_for(core, harness);
    if codex_untrusted {
        emit_codex_hooks_trust_once(core);
    }
    reload
}

/// 세션을 띄울 때 해당 하니스의 훅·규칙·스킬 설치와 옛 흔적 정리, 훅 상태 갱신,
/// codex 훅 신뢰 안내 알림을 한 번에 처리한다(B3-2 `adapter`가 호출). hermes는 `prepare_hermes`다.
/// 실패해도 훅 상태·알림만 남기고 세션 기동은 막지 않는다(spec/03 10.2절, spec/04 1절).
pub async fn prepare_for_session(core: &Core, harness: Harness, workspace_cwd: Option<&Path>) {
    let st = state::state_for(core);
    let _guard = st.install_lock.lock().await;
    let home = core.home().clone();
    let cwd = workspace_cwd.map(Path::to_path_buf);
    let coordinator = core.settings().experimental_coordinator;
    let work = blocking(move || {
        let report = install_hooks(&home, harness)?;
        if let Some(cwd) = &cwd {
            cleanup_legacy_hooks(&home, cwd)?;
        } else {
            let _ = cleanup_global_legacy_hooks(&home)?;
        }
        Ok(Installed {
            codex_untrusted: harness == Harness::Codex
                && (report.hooks_changed || !is_codex_hooks_trusted(&home)),
            skill_error: install_skills(&home, harness, coordinator)
                .err()
                .map(|e| e.message),
            reload: false,
        })
    });
    track(core, harness, work).await;
}

/// `prepare_for_session`의 hermes판. 설정은 `hermes` 명령으로 바꾸므로 실행 파일과 환경이 필요하다. 플러그인이나 설정이
/// 바뀌어 떠 있는 gateway가 다시 읽어야 하면 참이다. `current`면 그 홈을 지금 쓰는 홈으로 적고, 아니면 설치한 홈
/// 목록에만 더한다.
pub async fn prepare_hermes(
    core: &Core,
    hermes: &Path,
    exe: &Path,
    env: &ShellEnv,
    current: bool,
) -> bool {
    let st = state::state_for(core);
    let _guard = st.install_lock.lock().await;
    track(
        core,
        Harness::Hermes,
        install_hermes(core, hermes, exe, env, current),
    )
    .await
}

async fn install_hermes(
    core: &Core,
    hermes: &Path,
    exe: &Path,
    env: &ShellEnv,
    current: bool,
) -> Result<Installed, CoreError> {
    let (home, dir) = (core.home().clone(), hermes.to_path_buf());
    let coordinator = core.settings().experimental_coordinator;
    let (wrote, skill_error) = blocking(move || {
        hermes::remember_home(&home, &dir, current)?;
        let wrote = hermes::write_plugin(&home, &dir)?;
        let skill_error = skills::install_skills_in(&home, &dir.join("skills"), coordinator).err();
        Ok((wrote, skill_error.map(|e| e.message)))
    })
    .await?;
    let enabled = hermes::enable(hermes, exe, env).await?;
    Ok(Installed {
        codex_untrusted: false,
        skill_error,
        reload: enabled || wrote,
    })
}

/// 지정한 하니스의 전역 훅·허용 규칙·스킬을 다시 설치한다(`install.repair` 및 `hook-failed`의 '다시 설치' 단추).
pub async fn repair_harness(core: &Core, harness: Harness) -> Result<(), CoreError> {
    let st = state::state_for(core);
    let _guard = st.install_lock.lock().await;

    let before = observable_snapshot(core).await;
    let outcome = if harness == Harness::Hermes {
        repair_hermes(core).await
    } else {
        let home = core.home().clone();
        let coordinator = core.settings().experimental_coordinator;
        blocking(move || {
            install_hooks(&home, harness)?;
            let _ = cleanup_global_legacy_hooks(&home)?;
            install_skills(&home, harness, coordinator)?;
            Ok(())
        })
        .await
    };

    let result = match outcome {
        Ok(()) => {
            state::remove_all_issues_quiet(core, harness);
            Ok(())
        }
        Err(e) => {
            state::set_issue_quiet(
                core,
                harness,
                HookIssueKind::Install,
                e.message.clone(),
                e.text.clone(),
            );
            Err(e)
        }
    };
    let after = observable_snapshot(core).await;
    emit_if_observable_state_changed(core, &before, &after);
    state::sync_hook_failed_notice_for(core, harness);
    result
}

async fn repair_hermes(core: &Core) -> Result<(), CoreError> {
    let exe = env_probe::resolve(Harness::Hermes).await.ok_or_else(|| {
        CoreError::not_found("hermes 실행 파일을 찾지 못했다")
            .with_text("cli.not-found", [("harness", "hermes".to_owned())])
    })?;
    let env = env_probe::shell_env().await;
    let profile = crate::adapter::hermes::settings_profile(core);
    let hermes = crate::hermes_gateway::home(&exe, &env, profile.as_deref()).await?;
    let done = install_hermes(core, &hermes, &exe, &env, true).await?;
    if done.reload {
        crate::hermes_gateway::reload_plugins(&hermes).await?;
    }
    match done.skill_error {
        Some(why) => Err(CoreError::failed(why)),
        None => Ok(()),
    }
}

pub fn register(r: &mut Registry) {
    r.handle::<methods::InstallStatus, _, _>(
        |ctx, _p| async move { status_snapshot(&ctx.core).await },
    );
    r.handle::<methods::InstallHarnesses, _, _>(|ctx, _p| async move {
        Ok(harnesses::all(ctx.core.home()).await)
    });
    r.handle::<methods::InstallRepair, _, _>(|ctx, p| async move {
        repair_harness(&ctx.core, p.harness).await?;
        Ok(Empty {})
    });
    r.notice_action(NoticeKind::HookFailed, |core, act| async move {
        if act.action_id != notice_action_id::REINSTALL {
            return Err(CoreError::invalid(format!(
                "hook-failed가 모르는 단추다: {}",
                act.action_id
            )));
        }
        let harness = act
            .harness
            .ok_or_else(|| CoreError::invalid("hook-failed 알림에 대상 하니스가 없다"))?;
        repair_harness(&core, harness).await
    });
    r.notice_action(NoticeKind::CodexHooksTrust, |core, act| async move {
        if act.action_id != notice_action_id::MUTE {
            return Err(CoreError::invalid(format!(
                "codex-hooks-trust가 모르는 단추다: {}",
                act.action_id
            )));
        }
        state::mute_codex_hooks_trust(&core);
        Ok(())
    });
    r.on_shutdown(|core, _reason| async move {
        state::drop_state_for(&core);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claude_allow_rule_matches_instruction_run_line_character_for_character() {
        for path in ["/Users/a/Home", "/Users/O'Brien/My Home"] {
            let home = HomeEnv::isolated(Path::new(path));
            let rule = claude_allow_rule(&home);
            let inner = rule
                .strip_prefix("Bash(")
                .and_then(|s| s.strip_suffix(" *)"))
                .unwrap();
            let text = crate::templates::render_instructions_for_cli(
                crate::types::Seat::Main,
                false,
                false,
                &home.installed_exe(),
                None,
                None,
            );
            assert!(
                text.contains(&format!("\n    {inner}\n")),
                "규칙 실행 줄 {inner}이 지시문에 그대로 들어 있어야 한다"
            );
        }
    }

    #[test]
    fn legacy_skill_removal_never_follows_symlinks() {
        let tmp = tempfile::tempdir().unwrap();
        let home = HomeEnv::isolated(tmp.path());

        // 1. ergane 폴더가 ergane-cli를 가리키는 심링크일 때: 방금 설치한 스킬이 살아남는다.
        let claude_root = skill_root_dir(&home, Harness::Claude);
        std::fs::create_dir_all(&claude_root).unwrap();
        std::os::unix::fs::symlink("ergane-cli", claude_root.join("ergane")).unwrap();
        let cli_skill = install_skills(&home, Harness::Claude, true).unwrap();
        assert!(cli_skill.is_file());
        assert!(
            std::fs::symlink_metadata(claude_root.join("ergane"))
                .unwrap()
                .file_type()
                .is_symlink()
        );

        // 2. ergane/SKILL.md가 외부 파일을 가리키는 심링크일 때: 외부 파일과 심링크 모두 그대로 둔다.
        let outside = tmp.path().join("outside.md");
        std::fs::write(&outside, "<!-- @ergane-skill-version 0.6.4 -->\n").unwrap();
        let agy_legacy_dir = skill_root_dir(&home, Harness::Agy).join("ergane");
        std::fs::create_dir_all(&agy_legacy_dir).unwrap();
        std::os::unix::fs::symlink(&outside, agy_legacy_dir.join("SKILL.md")).unwrap();
        install_skills(&home, Harness::Agy, true).unwrap();
        assert!(outside.is_file());
        assert!(
            std::fs::symlink_metadata(agy_legacy_dir.join("SKILL.md"))
                .unwrap()
                .file_type()
                .is_symlink()
        );
    }

    #[test]
    fn skill_install_failure_midway_leaves_legacy_skill_intact_and_no_cli_skill() {
        let tmp = tempfile::tempdir().unwrap();
        let home = HomeEnv::isolated(tmp.path());
        let root = skill_root_dir(&home, Harness::Claude);
        let legacy_dir = root.join("ergane");
        std::fs::create_dir_all(&legacy_dir).unwrap();
        let legacy_body = "<!-- @ergane-skill-version 0.6.4 -->\n";
        std::fs::write(legacy_dir.join("SKILL.md"), legacy_body).unwrap();

        // 2단계(ergane-memory-cleanup) 자리에 일반 파일을 둬 폴더 생성이 실패하게 만든다.
        std::fs::write(root.join("ergane-memory-cleanup"), "blocker").unwrap();

        assert!(install_skills(&home, Harness::Claude, true).is_err());
        assert!(!skill_file_path(&home, Harness::Claude, "ergane-cli").exists());
        assert_eq!(
            std::fs::read_to_string(legacy_dir.join("SKILL.md")).unwrap(),
            legacy_body
        );
    }

    #[test]
    fn codex_hooks_trust_checks_state_sections_for_our_hook_indices() {
        let tmp = tempfile::tempdir().unwrap();
        let home = HomeEnv::isolated(tmp.path());
        std::fs::create_dir_all(home.codex_dir()).unwrap();
        // 사용자 훅이 앞에 하나 있어 우리 훅은 index 1에 놓인다.
        std::fs::write(
            hook_file_path(&home, Harness::Codex),
            r#"{"hooks":{"UserPromptSubmit":[{"hooks":[{"type":"command","command":"user"}]}]}}"#,
        )
        .unwrap();
        install_hooks(&home, Harness::Codex).unwrap();
        assert!(!is_codex_hooks_trusted(&home));

        let hooks_path = hook_file_path(&home, Harness::Codex);
        let toml_path = codex_config_toml_path(&home);
        let mut toml = std::fs::read_to_string(&toml_path).unwrap();
        toml.push_str(&format!(
            "\n[hooks.state.\"{}:user_prompt_submit:1:0\"]\ntrusted_hash = \"sha256:aaa\"\n\n\
             [hooks.state.\"{}:stop:0:0\"]\ntrusted_hash = \"sha256:bbb\"\n",
            hooks_path.display(),
            hooks_path.display()
        ));
        std::fs::write(&toml_path, &toml).unwrap();
        assert!(
            !is_codex_hooks_trusted(&home),
            "새로 더한 Interrupt 훅을 신뢰하지 않았으면 안내가 떠야 한다"
        );
        toml.push_str(&format!(
            "\n[hooks.state.\"{}:interrupt:0:0\"]\ntrusted_hash = \"sha256:ccc\"\n",
            hooks_path.display()
        ));
        std::fs::write(&toml_path, toml).unwrap();
        assert!(is_codex_hooks_trusted(&home));
    }
}
