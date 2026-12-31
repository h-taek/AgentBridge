//! B2-4 설치·문안·훅 상태 통합·정답(golden) 시험.
//! 모든 시험은 임시 HOME에서만 돌며 실제 사용자 홈(`~/.claude`, `~/.codex`, `~/.gemini`, `~/ergane`)을 건드리지 않는다.

mod common;

use std::collections::BTreeMap;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Barrier};
use std::time::{Duration, SystemTime};

use ergane_core::harness::Harness;
use ergane_core::install::{
    SelfInstallOutcome, cleanup_legacy_hooks, codex_config_toml_path, codex_rules_path,
    hook_command, hook_file_path, install_harness, install_hooks, install_hooks_with_clock,
    prepare_for_session, self_install, server_plugin_path, skill_file_path, skill_root_dir,
    tui_plugin_path, uninstall,
};
use ergane_core::launch_args::filter_launch_args;
use ergane_core::paths::HomeEnv;
use ergane_core::templates::{
    CLEANUP_SKILL_DIR_NAME, COORDINATOR_SKILL_DIR_NAME, GUIDE_SKILL_DIR_NAME, InstructionsInput,
    LEGACY_SKILL_DIR_NAME, ORCHESTRATION_SKILL_DIR_NAME, SKILL_DIR_NAME, SKILL_INSTALL_ORDER,
    SKILL_VERSION, render_instructions, render_run_command, render_skill_files, render_skill_md,
};
use ergane_core::trust::{trust_agy_workspace, trust_claude_folder};
use ergane_core::types::Seat;
use serde_json::{Value, json};

use common::TestCore;

fn golden_json(name: &str) -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/golden/install")
        .join(name);
    serde_json::from_slice(&std::fs::read(&path).unwrap_or_else(|e| {
        panic!("golden 파일을 읽지 못했다 ({}): {e}", path.display());
    }))
    .expect("valid golden json")
}

fn collect_tree_strings(root: &Path) -> BTreeMap<String, String> {
    fn walk(base: &Path, dir: &Path, out: &mut BTreeMap<String, String>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(meta) = std::fs::symlink_metadata(&path) else {
                continue;
            };
            if meta.is_dir() {
                walk(base, &path, out);
            } else if meta.is_file() {
                let rel = path
                    .strip_prefix(base)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/");
                out.insert(rel, std::fs::read_to_string(&path).unwrap());
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(root, root, &mut out);
    out
}

fn collect_tree_snapshots(root: &Path) -> BTreeMap<PathBuf, (Vec<u8>, SystemTime)> {
    fn walk(dir: &Path, out: &mut BTreeMap<PathBuf, (Vec<u8>, SystemTime)>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(meta) = std::fs::symlink_metadata(&path) else {
                continue;
            };
            if meta.is_dir() {
                walk(&path, out);
            } else if meta.is_file() {
                out.insert(
                    path.clone(),
                    (
                        std::fs::read(&path).unwrap(),
                        meta.modified().expect("mtime"),
                    ),
                );
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(root, &mut out);
    out
}

fn write_fake_exe(path: &Path, version: &str, sleep_ms: u64, payload_tag: &str) {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).unwrap();
    }
    let delay = if sleep_ms > 0 {
        format!("sleep 0.{sleep_ms:03}\n")
    } else {
        String::new()
    };
    let script = format!(
        "#!/bin/sh\n# tag:{payload_tag}\n{delay}if [ \"$1\" = \"--version\" ]; then\n  echo '{version}'\n  exit 0\nfi\nexit 0\n"
    );
    std::fs::write(path, script).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

// 잡는 결함: launchArgs 필터·지시문·스킬 본문이 TS 기준 구현 또는 spec/04·05 원문 코드 블록에서 한 글자라도 어긋난다.
#[test]
fn golden_pure_and_spec_blocks_match() {
    let pure = golden_json("pure.json");

    for case in pure["launchArgs"].as_array().unwrap() {
        let harness = Harness::parse(case["harness"].as_str().unwrap()).unwrap();
        let args: Vec<String> = case["args"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap().to_owned())
            .collect();
        let actual = filter_launch_args(harness, &args);
        assert_eq!(
            serde_json::to_value(&actual).unwrap(),
            case["result"],
            "launchArgs case {}",
            case["name"]
        );
    }

    // spec/04·05에서 뽑은 원문 코드 블록과 바이트 단위로 대조한다. 경로는 인용이 필요한 것으로 본다.
    let spec = golden_json("spec_blocks.json");
    let cli_path = Path::new("/Users/O'Brien/my home/ergane/bin/ergane");
    let run = render_run_command(cli_path);
    assert_eq!(run, "'/Users/O'\"'\"'Brien/my home/ergane/bin/ergane'");
    let skills = spec["skills"].as_object().unwrap();
    assert_eq!(skills.len(), SKILL_INSTALL_ORDER.len());
    // 코디네이터를 껐을 때는 켰을 때와 다른 파일만 따로 적혀 있다(spec/04 1절).
    let without = spec["skillsWithoutCoordinator"].as_object().unwrap();
    for (dir, expected, on) in skills
        .iter()
        .map(|(dir, files)| (dir, files.clone(), true))
        .chain(
            skills
                .iter()
                .filter(|(dir, _)| *dir != COORDINATOR_SKILL_DIR_NAME)
                .map(|(dir, files)| {
                    let mut files = files.clone();
                    for (path, body) in without
                        .get(dir)
                        .and_then(Value::as_object)
                        .into_iter()
                        .flatten()
                    {
                        files[path] = body.clone();
                    }
                    (dir, files, false)
                }),
        )
    {
        let actual: BTreeMap<String, String> = render_skill_files(dir, cli_path, on)
            .unwrap()
            .into_iter()
            .map(|f| (f.path.to_owned(), f.content))
            .collect();
        let expected: BTreeMap<String, String> = expected
            .as_object()
            .unwrap()
            .iter()
            .map(|(path, body)| {
                let body = body
                    .as_str()
                    .unwrap()
                    .replace("<globalDir>", "/Users/O'Brien/my home/ergane/global")
                    .replace("<SKILL_VERSION>", SKILL_VERSION);
                (path.clone(), body)
            })
            .collect();
        assert_eq!(actual, expected, "{dir} {on}");
    }

    let g_idx = Path::new("/Users/a/ergane/global/profiles/default/index.md");
    let p_idx = Path::new("/Users/a/ergane/global/projects/proj/index.md");
    let replace_spec05_vars = |raw: &str| {
        raw.replace("<run>", &run)
            .replace("<전역 index.md 절대 경로>", &g_idx.to_string_lossy())
            .replace("<프로젝트 index.md 절대 경로>", &p_idx.to_string_lossy())
    };
    let spec_main_both = replace_spec05_vars(spec["instructions"]["mainBoth"].as_str().unwrap());
    let spec_sub_both = replace_spec05_vars(spec["instructions"]["subBoth"].as_str().unwrap());
    // 오케스트레이터의 글은 서브의 글에서 두 곳만 다르다(spec/05 1.5절).
    let (sub_head, sub_tail) = spec_sub_both.split_once("Run command").unwrap();
    let (sub_memory, _) = sub_tail.split_once("## Subagents").unwrap();
    let spec_orchestrator_both = format!(
        "{sub_head}{}\nRun command{sub_memory}{}",
        spec["instructions"]["orchestratorOpen"].as_str().unwrap(),
        spec["instructions"]["orchestratorSubagents"]
            .as_str()
            .unwrap()
    );
    let bullet_both = replace_spec05_vars(spec["instructions"]["bulletBoth"].as_str().unwrap());
    let bullet_global =
        replace_spec05_vars(spec["instructions"]["bulletGlobalOnly"].as_str().unwrap());
    let bullet_project =
        replace_spec05_vars(spec["instructions"]["bulletProjectOnly"].as_str().unwrap());

    let spec_main_without = spec_main_both.replacen(
        spec["instructions"]["coordinatorItem"].as_str().unwrap(),
        "",
        1,
    );
    assert_ne!(spec_main_without, spec_main_both);

    for (seat, coordinator, base) in [
        (Seat::Main, true, &spec_main_both),
        (Seat::Main, false, &spec_main_without),
        (Seat::Sub, true, &spec_sub_both),
        (Seat::Orchestrator, true, &spec_orchestrator_both),
        (Seat::Orchestrator, false, &spec_orchestrator_both),
    ] {
        assert_eq!(
            render_instructions(&InstructionsInput {
                seat,
                coordinator,
                desktop: false,
                run: &run,
                global_index_path: Some(g_idx),
                project_index_path: Some(p_idx),
            }),
            *base
        );
        assert_eq!(
            render_instructions(&InstructionsInput {
                seat,
                coordinator,
                desktop: false,
                run: &run,
                global_index_path: Some(g_idx),
                project_index_path: None,
            }),
            base.replacen(&bullet_both, &bullet_global, 1)
        );
        assert_eq!(
            render_instructions(&InstructionsInput {
                seat,
                coordinator,
                desktop: false,
                run: &run,
                global_index_path: None,
                project_index_path: Some(p_idx),
            }),
            base.replacen(&bullet_both, &bullet_project, 1)
        );
        assert_eq!(
            render_instructions(&InstructionsInput {
                seat,
                coordinator,
                desktop: false,
                run: &run,
                global_index_path: None,
                project_index_path: None,
            }),
            base.replacen(&format!("{bullet_both}\n"), "", 1)
        );
        assert_eq!(
            render_instructions(&InstructionsInput {
                seat,
                coordinator,
                desktop: true,
                run: &run,
                global_index_path: Some(g_idx),
                project_index_path: Some(p_idx),
            }),
            format!(
                "{base}\n{}",
                spec["instructions"]["browser"].as_str().unwrap()
            )
        );
    }
}

// 잡는 결함: 신뢰 선점·codex config.toml 병합·깨진 JSON 백업·옛 프로젝트/전역 훅 정리의 디스크 바이트가 TS와 달라진다.
#[test]
fn golden_fs_effects_trust_toml_backup_and_legacy_cleanup() {
    let fx = golden_json("fs_effects.json");
    let fixed_now = fx["fixedNowMs"].as_u64().unwrap() as u128;

    // 1. 신뢰 선점: 빈 홈과 기존 키 보존
    {
        let tmp = tempfile::tempdir().unwrap();
        let home = HomeEnv::isolated(tmp.path());
        trust_agy_workspace(&home, Path::new("/fixed/trees/MixedCase-Bridge")).unwrap();
        trust_claude_folder(&home, Path::new("/fixed/trees/MixedCase-Bridge")).unwrap();
        assert_eq!(
            serde_json::to_value(collect_tree_strings(tmp.path())).unwrap(),
            fx["trustFresh"]
        );
    }
    {
        let tmp = tempfile::tempdir().unwrap();
        let home = HomeEnv::isolated(tmp.path());
        std::fs::create_dir_all(tmp.path().join(".gemini/antigravity-cli")).unwrap();
        std::fs::write(
            tmp.path().join(".gemini/antigravity-cli/settings.json"),
            r#"{"theme":"dark","nested":{"keep":[1,2]},"trustedWorkspaces":["/existing/ws"]}"#,
        )
        .unwrap();
        std::fs::write(
            tmp.path().join(".claude.json"),
            r#"{"numStartups":12,"projects":{"/existing/proj":{"hasTrustDialogAccepted":false,"allowedTools":["Read"]},"/fixed/trees/Tower-Bridge":{"lastSessionId":"abc"}}}"#,
        )
        .unwrap();
        trust_agy_workspace(&home, Path::new("/fixed/trees/Tower-Bridge")).unwrap();
        trust_claude_folder(&home, Path::new("/fixed/trees/Tower-Bridge")).unwrap();
        assert_eq!(
            serde_json::to_value(collect_tree_strings(tmp.path())).unwrap(),
            fx["trustPreserved"]
        );
    }

    // 2. codex config.toml 다섯 경우
    let toml_cases: &[(&str, Option<&str>)] = &[
        ("fresh", None),
        (
            "preserveUserSection",
            Some("# user comment\n[user_section]\nmy_setting = \"preserved\"\n"),
        ),
        (
            "migrateLegacyMarker",
            Some(
                "[model]\nname = \"o3\"\n\n# AgentBridge:start\n[features]\nhooks = true\n# AgentBridge:end\n",
            ),
        ),
        (
            "userAlreadyHasFeaturesWithStaleBlock",
            Some(
                "[features]\nhooks = true\nweb_search = true\n\n# Ergane BEGIN\n[features]\nhooks = true\n# Ergane END\n",
            ),
        ),
        (
            "userAlreadyHasFeaturesNoBlock",
            Some("[features]\nhooks = false\n"),
        ),
    ];
    for (name, initial) in toml_cases {
        let tmp = tempfile::tempdir().unwrap();
        let home = HomeEnv::isolated(tmp.path());
        if let Some(init) = initial {
            std::fs::create_dir_all(home.codex_dir()).unwrap();
            std::fs::write(codex_config_toml_path(&home), init).unwrap();
        }
        install_hooks_with_clock(&home, Harness::Codex, Some(fixed_now)).unwrap();
        let actual = std::fs::read_to_string(codex_config_toml_path(&home)).ok();
        let expected = match *name {
            // These two TS cases appended the managed table after the user tables.
            "preserveUserSection" => Some(
                "# Ergane BEGIN\n[features]\nhooks = true\n# Ergane END\n# user comment\n[user_section]\nmy_setting = \"preserved\"\n",
            ),
            "migrateLegacyMarker" => Some(
                "# Ergane BEGIN\n[features]\nhooks = true\n# Ergane END\n[model]\nname = \"o3\"\n\n",
            ),
            _ => fx["codexConfigToml"][name].as_str(),
        };
        assert_eq!(actual.as_deref(), expected, "codex config.toml case {name}");
    }

    // 3. 깨진 JSON 백업
    {
        let tmp = tempfile::tempdir().unwrap();
        let home = HomeEnv::isolated(tmp.path());
        std::fs::create_dir_all(home.codex_dir()).unwrap();
        std::fs::write(hook_file_path(&home, Harness::Codex), "{not valid json").unwrap();
        install_hooks_with_clock(&home, Harness::Codex, Some(fixed_now)).unwrap();

        let files = collect_tree_strings(tmp.path());
        let backup_key = fx["brokenJsonBackup"]["backupKey"].as_str().unwrap();
        assert_eq!(
            files.get(backup_key).map(String::as_str),
            fx["brokenJsonBackup"]["backupBytes"].as_str()
        );
        let recreated: Value = serde_json::from_str(&files[".codex/hooks.json"]).unwrap();
        assert!(recreated["hooks"]["UserPromptSubmit"].is_array());
    }

    // 4. 구버전 프로젝트(.codex·.agents)와 전역(~/.agents/hooks.json) 잔재 정리 + 전역 폴더 가드
    {
        let tmp = tempfile::tempdir().unwrap();
        let home_dir = tmp.path().join("home");
        let cwd = tmp.path().join("project");
        let home = HomeEnv::isolated(&home_dir);

        std::fs::create_dir_all(cwd.join(".codex")).unwrap();
        std::fs::write(
            cwd.join(".codex/hooks.json"),
            r#"{"hooks":{"UserPromptSubmit":[{"hooks":[{"type":"command","command":"mine"}],"_ergane_managed":true},{"hooks":[{"type":"command","command":"theirs"}]}],"SessionStart":[{"hooks":[{"type":"command","command":"mine2"}],"_ergane_managed":true}]}}"#,
        )
        .unwrap();
        std::fs::write(
            cwd.join(".codex/config.toml"),
            "[user]\nkeep = 1\n\n# Ergane BEGIN\n[features]\nhooks = true\n# Ergane END\n",
        )
        .unwrap();
        std::fs::create_dir_all(cwd.join(".agents")).unwrap();
        std::fs::write(
            cwd.join(".agents/hooks.json"),
            r#"{"ergane-memory":{"enabled":true},"someone-else":{"enabled":true}}"#,
        )
        .unwrap();
        std::fs::create_dir_all(home_dir.join(".agents")).unwrap();
        std::fs::write(
            home_dir.join(".agents/hooks.json"),
            r#"{"ergane-memory":{"enabled":true},"orca-status":{"enabled":true}}"#,
        )
        .unwrap();

        let cleaned = cleanup_legacy_hooks(&home, &cwd).unwrap();
        assert_eq!(cleaned.len(), 4);
        assert_eq!(
            serde_json::to_value(collect_tree_strings(tmp.path())).unwrap(),
            fx["legacyCleanupKeepForeign"]
        );

        assert!(cleanup_legacy_hooks(&home, &home_dir).is_err());
        assert!(cleanup_legacy_hooks(&home, &home_dir.join(".codex")).is_err());
    }
    {
        let tmp = tempfile::tempdir().unwrap();
        let home_dir = tmp.path().join("home");
        let cwd = tmp.path().join("project");
        let home = HomeEnv::isolated(&home_dir);

        std::fs::create_dir_all(cwd.join(".codex")).unwrap();
        std::fs::write(
            cwd.join(".codex/hooks.json"),
            r#"{"hooks":{"Stop":[{"hooks":[{"type":"command","command":"mine"}],"_ergane_managed":true}]}}"#,
        )
        .unwrap();
        std::fs::write(
            cwd.join(".codex/config.toml"),
            "# Ergane BEGIN\n[features]\nhooks = true\n# Ergane END\n",
        )
        .unwrap();
        std::fs::create_dir_all(cwd.join(".agents")).unwrap();
        std::fs::write(
            cwd.join(".agents/hooks.json"),
            r#"{"ergane-memory":{"enabled":true}}"#,
        )
        .unwrap();

        cleanup_legacy_hooks(&home, &cwd).unwrap();
        assert_eq!(std::fs::read_dir(&cwd).unwrap().count(), 0);
        assert_eq!(
            serde_json::to_value(collect_tree_strings(tmp.path())).unwrap(),
            fx["legacyCleanupEmptyShells"]["files"]
        );
    }
}

// 잡는 결함: 재설치 시 mtime이 바뀌어 하니스가 신뢰를 다시 묻거나, 남의 항목이 손상되거나,
// 옛 헬퍼 js·SessionStart·옛 스킬이 남거나, uninstall 뒤 우리 항목이 남거나 남의 항목·저장소가 지워진다.
#[test]
fn full_lifecycle_idempotence_foreign_preservation_legacy_cleanup_and_uninstall() {
    let tmp = tempfile::tempdir().unwrap();
    let home = HomeEnv::isolated(tmp.path());

    // 저장소 데이터(uninstall이 절대 건드리면 안 되는 파일)
    let ws_turns = home
        .installed_root()
        .join("workspaces/app-1a2b/turns.jsonl");
    std::fs::create_dir_all(ws_turns.parent().unwrap()).unwrap();
    std::fs::write(&ws_turns, "{\"id\":\"t1\"}\n").unwrap();

    // 남의 설정 + 옛 흔적(헬퍼 js 커맨드, SessionStart, 옛 permissions.allow, 옛 스킬, 전역 ~/.agents/hooks.json) 심기
    std::fs::create_dir_all(home.claude_dir()).unwrap();
    std::fs::write(
        hook_file_path(&home, Harness::Claude),
        serde_json::to_string_pretty(&json!({
            "model": "claude-opus-4-6",
            "hooks": {
                "SessionStart": [
                    { "hooks": [{ "type": "command", "command": "echo user-session-start" }] },
                    { "hooks": [{ "type": "command", "command": "ELECTRON_RUN_AS_NODE=1 /app/Electron /x/agentbridge-memory.js inject --agent claude --event SessionStart" }] }
                ],
                "PermissionRequest": [
                    { "hooks": [{ "type": "command", "command": "/x/agentbridge-memory.js inject --event PermissionRequest" }] }
                ],
                "UserPromptSubmit": [
                    { "hooks": [{ "type": "command", "command": "echo user-ups" }] },
                    { "hooks": [{ "type": "command", "command": "if [ -x /old ]; then /old/agentbridge hook --agent claude --event UserPromptSubmit; fi" }] }
                ]
            },
            "permissions": {
                "defaultMode": "auto",
                "allow": [
                    "Bash(git status)",
                    "Bash('/Applications/IDE.app/Electron' /Users/x/agentbridge/bin/agentbridge.js *)"
                ]
            }
        }))
        .unwrap(),
    )
    .unwrap();

    std::fs::create_dir_all(home.codex_dir()).unwrap();
    std::fs::write(
        hook_file_path(&home, Harness::Codex),
        serde_json::to_string_pretty(&json!({
            "hooks": {
                "SessionStart": [
                    { "hooks": [{ "type": "command", "command": "stale" }], "_agentbridge_managed": true }
                ],
                "UserPromptSubmit": [
                    { "hooks": [{ "type": "command", "command": "echo codex-user" }] },
                    { "hooks": [{ "type": "command", "command": "old-ab" }], "_agentbridge_managed": true }
                ]
            }
        }))
        .unwrap(),
    )
    .unwrap();
    std::fs::write(codex_config_toml_path(&home), "[model]\nname = \"o3\"\n").unwrap();

    std::fs::create_dir_all(home.gemini_dir().join("config")).unwrap();
    std::fs::write(
        hook_file_path(&home, Harness::Agy),
        serde_json::to_string_pretty(&json!({
            "foreign-group": { "enabled": true },
            "ergane-memory": {
                "enabled": true,
                "SessionStart": [{ "type": "command", "command": "old-agy" }]
            }
        }))
        .unwrap(),
    )
    .unwrap();

    std::fs::create_dir_all(home.agents_dir()).unwrap();
    std::fs::write(
        home.agents_dir().join("hooks.json"),
        r#"{"ergane-memory":{"enabled":true},"orca":{"enabled":true}}"#,
    )
    .unwrap();

    // claude에는 우리 옛 스킬(표지 있음, 지워져야 함), codex에는 남이 만든 동명 ergane 스킬(표지 없음, 보존돼야 함)
    let claude_legacy_skill = skill_file_path(&home, Harness::Claude, LEGACY_SKILL_DIR_NAME);
    std::fs::create_dir_all(claude_legacy_skill.parent().unwrap()).unwrap();
    std::fs::write(
        &claude_legacy_skill,
        "---\nname: ergane\n---\n<!-- @ergane-skill-version 0.6.4 -->\n",
    )
    .unwrap();

    let codex_foreign_skill = skill_file_path(&home, Harness::Codex, LEGACY_SKILL_DIR_NAME);
    std::fs::create_dir_all(codex_foreign_skill.parent().unwrap()).unwrap();
    let foreign_skill_body = "---\nname: ergane\n---\n남이 만든 같은 이름의 스킬\n";
    std::fs::write(&codex_foreign_skill, foreign_skill_body).unwrap();

    // 세 하니스 설치
    for h in Harness::ALL {
        install_harness(&home, h, true).unwrap();
    }

    // 정리·설치 결과 확인
    assert!(!claude_legacy_skill.exists());
    assert_eq!(
        std::fs::read_to_string(&codex_foreign_skill).unwrap(),
        foreign_skill_body
    );

    let claude_json: Value = serde_json::from_str(
        &std::fs::read_to_string(hook_file_path(&home, Harness::Claude)).unwrap(),
    )
    .unwrap();
    assert_eq!(claude_json["model"], "claude-opus-4-6");
    assert_eq!(
        claude_json["hooks"]["SessionStart"],
        json!([{ "hooks": [{ "type": "command", "command": "echo user-session-start" }] }])
    );
    assert!(claude_json["hooks"].get("PermissionRequest").is_none());
    assert_eq!(
        claude_json["hooks"]["UserPromptSubmit"],
        json!([
            { "hooks": [{ "type": "command", "command": "echo user-ups" }] },
            { "hooks": [{ "type": "command", "command": hook_command(&home, Harness::Claude, "UserPromptSubmit") }] }
        ])
    );
    assert_eq!(
        claude_json["permissions"]["allow"],
        json!([
            "Bash(git status)",
            format!("Bash({} *)", home.installed_exe().display())
        ])
    );

    let codex_json: Value = serde_json::from_str(
        &std::fs::read_to_string(hook_file_path(&home, Harness::Codex)).unwrap(),
    )
    .unwrap();
    assert!(codex_json["hooks"].get("SessionStart").is_none());
    assert_eq!(
        codex_json["hooks"]["UserPromptSubmit"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert_eq!(
        std::fs::read_to_string(codex_rules_path(&home)).unwrap(),
        format!(
            "prefix_rule(pattern=[\"{}\"], decision=\"allow\")\n",
            home.installed_exe().display()
        )
    );

    let agy_json: Value = serde_json::from_str(
        &std::fs::read_to_string(hook_file_path(&home, Harness::Agy)).unwrap(),
    )
    .unwrap();
    assert_eq!(agy_json["foreign-group"]["enabled"], true);
    assert!(agy_json["ergane-memory"].get("SessionStart").is_none());
    assert!(agy_json["ergane-memory"]["PreInvocation"].is_array());
    assert!(agy_json["ergane-memory"]["Stop"].is_array());

    // 스킬 폴더 안에 사용자가 넣어 둔 파일(uninstall 뒤에도 남아야 함)
    let extra_user_file = skill_root_dir(&home, Harness::Claude)
        .join(CLEANUP_SKILL_DIR_NAME)
        .join("notes.txt");
    std::fs::write(&extra_user_file, "keep me").unwrap();

    // opencode와 hermes 플러그인: 채울 자리가 남지 않고, 같은 폴더의 남의 플러그인은 제거 뒤에도 남는다.
    let plugins = [
        server_plugin_path(&home),
        tui_plugin_path(&home),
        hook_file_path(&home, Harness::Hermes),
    ];
    for p in &plugins {
        let body = std::fs::read_to_string(p).unwrap();
        for slot in ["__TABS__", "__ROOTS__", "__CLI__", "__RUN__", "__REFINE"] {
            assert!(!body.contains(slot), "{}", p.display());
        }
    }
    let foreign_plugin = home.opencode_dir().join("plugins/mine.js");
    std::fs::write(&foreign_plugin, "export default {}\n").unwrap();

    // 다시 설치해도 바이트·mtime 변화가 전혀 없어야 한다.
    let before_reinstall = collect_tree_snapshots(tmp.path());
    std::thread::sleep(Duration::from_millis(30));
    for h in Harness::ALL {
        let rep = install_harness(&home, h, true).unwrap();
        assert!(
            !rep.hooks_changed,
            "{h} 재설치에서 hooks_changed가 참이면 안 된다"
        );
    }
    let after_reinstall = collect_tree_snapshots(tmp.path());
    assert_eq!(
        before_reinstall, after_reinstall,
        "재설치 뒤 바이트나 mtime이 바뀌었다"
    );

    // uninstall: 우리 항목만 사라지고 남의 항목·저장소는 그대로 남는다.
    let report = uninstall(&home).unwrap();
    assert!(report.lines[0].contains("걷어냈다"), "{:?}", report.lines);

    assert!(!codex_rules_path(&home).exists());
    assert!(!codex_rules_path(&home).parent().unwrap().exists());
    for p in &plugins {
        assert!(!p.exists(), "{}", p.display());
    }
    assert!(!plugins[1].parent().unwrap().exists());
    assert!(!plugins[2].parent().unwrap().exists());
    assert!(foreign_plugin.is_file());
    for h in Harness::ALL {
        for dir in [
            SKILL_DIR_NAME,
            ORCHESTRATION_SKILL_DIR_NAME,
            CLEANUP_SKILL_DIR_NAME,
            GUIDE_SKILL_DIR_NAME,
        ] {
            assert!(!skill_file_path(&home, h, dir).exists());
            let refs = skill_root_dir(&home, h).join(dir).join("references");
            assert!(!refs.exists(), "{}", refs.display());
        }
    }
    assert_eq!(
        std::fs::read_to_string(&extra_user_file).unwrap(),
        "keep me"
    );
    assert_eq!(
        std::fs::read_to_string(&codex_foreign_skill).unwrap(),
        foreign_skill_body
    );
    assert!(ws_turns.is_file());

    let claude_after: Value = serde_json::from_str(
        &std::fs::read_to_string(hook_file_path(&home, Harness::Claude)).unwrap(),
    )
    .unwrap();
    assert_eq!(
        claude_after,
        json!({
            "model": "claude-opus-4-6",
            "hooks": {
                "SessionStart": [
                    { "hooks": [{ "type": "command", "command": "echo user-session-start" }] }
                ],
                "UserPromptSubmit": [
                    { "hooks": [{ "type": "command", "command": "echo user-ups" }] }
                ]
            },
            "permissions": {
                "defaultMode": "auto",
                "allow": ["Bash(git status)"]
            }
        })
    );

    let codex_after: Value = serde_json::from_str(
        &std::fs::read_to_string(hook_file_path(&home, Harness::Codex)).unwrap(),
    )
    .unwrap();
    assert_eq!(
        codex_after,
        json!({
            "hooks": {
                "UserPromptSubmit": [
                    { "hooks": [{ "type": "command", "command": "echo codex-user" }] }
                ]
            }
        })
    );
    let toml_after = std::fs::read_to_string(codex_config_toml_path(&home)).unwrap();
    assert!(!toml_after.contains("Ergane"));
    assert!(toml_after.contains("name = \"o3\""));

    let agy_after: Value = serde_json::from_str(
        &std::fs::read_to_string(hook_file_path(&home, Harness::Agy)).unwrap(),
    )
    .unwrap();
    assert_eq!(agy_after, json!({ "foreign-group": { "enabled": true } }));

    let again = uninstall(&home).unwrap();
    assert_eq!(
        again.lines,
        vec!["걷어낼 것이 없다. 전역에 깔린 우리 항목이 없다."]
    );
}

// 잡는 결함: self-install 둘이 동시에 돌아 바이너리를 두 번 덮어쓰거나, 더 새 버전 설치본을 옛 버전으로 내리거나,
// 옛 JS 실행 파일을 남긴다.
#[test]
fn self_install_concurrency_version_guards_and_legacy_bin_cleanup() {
    let tmp = tempfile::tempdir().unwrap();
    let home = HomeEnv::isolated(tmp.path());

    // 옛 JS 실행 파일과 dev-bin 흔적을 미리 둔다(spec/03 12.1절).
    let bin_dir = home.installed_root().join("bin");
    let dev_bin = home.installed_root().join("dev-bin");
    std::fs::create_dir_all(&bin_dir).unwrap();
    std::fs::create_dir_all(&dev_bin).unwrap();
    std::fs::write(bin_dir.join("agentbridge.js"), "// old").unwrap();
    std::fs::write(bin_dir.join("agentbridge-memory.js"), "// old").unwrap();
    std::fs::write(dev_bin.join("agentbridge.js"), "// old dev").unwrap();

    let bundle_dir = tmp.path().join("bundle");
    let exe_a = bundle_dir.join("ergane-a");
    let exe_b = bundle_dir.join("ergane-b");
    // 같은 버전(0.12.2)이되 스크립트 태그를 다르게 두어 어느 쪽이 실제로 복사했는지 확인하고,
    // --version 실행에 짧은 지연을 두어 두 스레드가 동시에 잠금 경합에 들어가게 한다.
    write_fake_exe(&exe_a, "0.12.2", 80, "copy-from-A");
    write_fake_exe(&exe_b, "0.12.2", 80, "copy-from-B");

    let barrier = Arc::new(Barrier::new(2));
    let mut handles = Vec::new();
    for candidate in [exe_a.clone(), exe_b.clone()] {
        let h = home.clone();
        let b = barrier.clone();
        handles.push(std::thread::spawn(move || {
            b.wait();
            self_install(&h, &candidate).unwrap()
        }));
    }
    let outcomes: Vec<SelfInstallOutcome> =
        handles.into_iter().map(|h| h.join().unwrap()).collect();

    let installed_count = outcomes
        .iter()
        .filter(|&&o| o == SelfInstallOutcome::Installed)
        .count();
    assert_eq!(
        installed_count, 1,
        "동시 self-install 중 복사는 정확히 한 번만 일어나야 한다: {outcomes:?}"
    );
    assert!(
        outcomes.iter().all(|o| matches!(
            o,
            SelfInstallOutcome::Installed
                | SelfInstallOutcome::CoreRunning
                | SelfInstallOutcome::Unchanged
        )),
        "예상 밖 결과: {outcomes:?}"
    );

    // 옛 JS 파일과 dev-bin은 모두 지워져야 한다.
    assert!(!bin_dir.join("agentbridge.js").exists());
    assert!(!bin_dir.join("agentbridge-memory.js").exists());
    assert!(!dev_bin.exists());

    // 같은 버전으로 다시 돌리면 Unchanged이고 inode가 그대로다(재복사 없음).
    let installed_path = home.installed_exe();
    let ino_before = std::fs::metadata(&installed_path).unwrap().ino();
    assert_eq!(
        self_install(&home, &exe_a).unwrap(),
        SelfInstallOutcome::Unchanged
    );
    assert_eq!(
        std::fs::metadata(&installed_path).unwrap().ino(),
        ino_before
    );

    // 더 새 버전(0.13.0)이면 덮어쓴다.
    let exe_newer = bundle_dir.join("ergane-0.13.0");
    write_fake_exe(&exe_newer, "0.13.0", 0, "v0.13.0");
    assert_eq!(
        self_install(&home, &exe_newer).unwrap(),
        SelfInstallOutcome::Installed
    );
    assert!(
        std::fs::read_to_string(&installed_path)
            .unwrap()
            .contains("tag:v0.13.0")
    );

    // 이미 더 새 버전(0.13.0)이 깔려 있으면 옛 버전(0.12.2, 0.12.9+dev...)은 newer-installed로 거절된다.
    let ino_newer = std::fs::metadata(&installed_path).unwrap().ino();
    assert_eq!(
        self_install(&home, &exe_a).unwrap(),
        SelfInstallOutcome::NewerInstalled
    );
    let exe_old_dev = bundle_dir.join("ergane-0.12.9-dev");
    write_fake_exe(
        &exe_old_dev,
        "0.12.9+dev.20261216090000000.ffff",
        0,
        "old-dev",
    );
    assert_eq!(
        self_install(&home, &exe_old_dev).unwrap(),
        SelfInstallOutcome::NewerInstalled
    );
    assert_eq!(std::fs::metadata(&installed_path).unwrap().ino(), ino_newer);
}

// 잡는 결함: 훅 설치 실패가 install.status·hooks.changed·hook-failed 알림으로 드러나지 않거나,
// 'reinstall' 알림 단추가 install.repair로 이어지지 않거나, 미신뢰 codex 훅 안내가 오지 않는다.
#[tokio::test]
async fn core_rpc_status_repair_hook_failed_action_and_codex_trust_notice() {
    let t = TestCore::start().await;
    let mut host = t.host().await;

    let initial = host.request("install.status", json!({})).await.unwrap();
    assert!(
        initial["hooks"]
            .as_array()
            .unwrap()
            .iter()
            .all(|i| i["installed"] == false)
    );
    assert_eq!(initial["issues"], json!([]));

    // ~/.claude/settings.json 자리에 폴더를 만들어 훅 설치 실패를 유발한다.
    let claude_settings = hook_file_path(t.core.home(), Harness::Claude);
    std::fs::create_dir_all(&claude_settings).unwrap();

    prepare_for_session(&t.core, Harness::Claude, None).await;

    let _ = host
        .next_event_named("hooks.changed", Duration::from_secs(2))
        .await
        .expect("훅 실패 시 hooks.changed 이벤트가 와야 한다");
    let notice = host
        .next_event_named("notice", Duration::from_secs(2))
        .await
        .expect("훅 실패 시 hook-failed 알림이 와야 한다");
    assert_eq!(notice["params"]["kind"], "hook-failed");
    assert_eq!(notice["params"]["harness"], "claude");
    assert_eq!(
        notice["params"]["actions"],
        json!([{ "id": "reinstall", "label": "다시 설치" }])
    );
    let notice_id = notice["params"]["noticeId"].as_str().unwrap().to_owned();

    let broken_status = host.request("install.status", json!({})).await.unwrap();
    assert_eq!(broken_status["issues"].as_array().unwrap().len(), 1);
    assert_eq!(broken_status["issues"][0]["harness"], "claude");
    assert_eq!(broken_status["issues"][0]["kind"], "install");

    // 장애 원인을 치우고 알림 단추 'reinstall'을 누르면 install.repair가 돌아 복구된다.
    std::fs::remove_dir_all(&claude_settings).unwrap();
    host.request(
        "notice.action",
        json!({ "noticeId": notice_id, "actionId": "reinstall" }),
    )
    .await
    .unwrap();

    let _ = host
        .next_event_named("hooks.changed", Duration::from_secs(2))
        .await
        .expect("수리 뒤 hooks.changed 이벤트가 와야 한다");

    let repaired = host.request("install.status", json!({})).await.unwrap();
    assert_eq!(repaired["issues"], json!([]));
    let claude_hook = repaired["hooks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["harness"] == "claude")
        .unwrap();
    assert_eq!(claude_hook["installed"], true);
    let claude_skill = repaired["skills"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["harness"] == "claude")
        .unwrap();
    assert_eq!(claude_skill["installed"], true);
    assert_eq!(claude_skill["version"], SKILL_VERSION);
    let claude_allow = repaired["allowRules"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["harness"] == "claude")
        .unwrap();
    assert_eq!(claude_allow["installed"], true);

    // codex 첫 세션 준비: 아직 신뢰 기록이 없으므로 codex-hooks-trust 알림이 한 번만 온다.
    prepare_for_session(&t.core, Harness::Codex, None).await;
    let codex_notice = host
        .next_event_named("notice", Duration::from_secs(2))
        .await
        .expect("codex-hooks-trust 알림이 와야 한다");
    assert_eq!(codex_notice["params"]["kind"], "codex-hooks-trust");
    assert_eq!(codex_notice["params"]["harness"], "codex");
    assert_eq!(
        codex_notice["params"]["actions"],
        json!([{ "id": "mute", "label": "다시 보지 않기" }])
    );
    let codex_notice_id = codex_notice["params"]["noticeId"]
        .as_str()
        .unwrap()
        .to_owned();

    prepare_for_session(&t.core, Harness::Codex, None).await;
    assert!(
        host.next_event_named("notice", Duration::from_millis(150))
            .await
            .is_none(),
        "같은 core에서 codex-hooks-trust가 중복 발행되면 안 된다"
    );

    host.request(
        "notice.action",
        json!({ "noticeId": codex_notice_id, "actionId": "mute" }),
    )
    .await
    .unwrap();
}

// ─── 2-4 수정 라운드 1: 검토 지적 회귀 시험 ───

fn is_symlink(path: &Path) -> bool {
    std::fs::symlink_metadata(path)
        .map(|m| m.file_type().is_symlink())
        .unwrap_or(false)
}

// 잡는 결함: 프로젝트의 `.codex`·`.agents` 폴더나 그 안의 파일이 심링크일 때 옛 훅 정리가 링크를 따라가
// 다른 위치의 설정을 고치거나 지운다(링크 자체를 지우거나 바꾸는 것도 결함).
#[test]
fn legacy_cleanup_skips_symlinked_project_dirs_and_files() {
    let managed_hooks = r#"{"hooks":{"Stop":[{"hooks":[{"type":"command","command":"mine"}],"_ergane_managed":true}]}}"#;
    let managed_toml = "# Ergane BEGIN\n[features]\nhooks = true\n# Ergane END\n";
    let agents_json = r#"{"ergane-memory":{"enabled":true}}"#;

    // 폴더 심링크: `.codex`와 `.agents` 모두 바깥 폴더를 가리킨다.
    {
        let tmp = tempfile::tempdir().unwrap();
        let home = HomeEnv::isolated(&tmp.path().join("home"));
        let cwd = tmp.path().join("project");
        let outside_codex = tmp.path().join("outside_codex");
        let outside_agents = tmp.path().join("outside_agents");
        std::fs::create_dir_all(&cwd).unwrap();
        std::fs::create_dir_all(&outside_codex).unwrap();
        std::fs::create_dir_all(&outside_agents).unwrap();
        std::fs::write(outside_codex.join("hooks.json"), managed_hooks).unwrap();
        std::fs::write(outside_codex.join("config.toml"), managed_toml).unwrap();
        std::fs::write(outside_agents.join("hooks.json"), agents_json).unwrap();
        std::os::unix::fs::symlink(&outside_codex, cwd.join(".codex")).unwrap();
        std::os::unix::fs::symlink(&outside_agents, cwd.join(".agents")).unwrap();

        let cleaned = cleanup_legacy_hooks(&home, &cwd).unwrap();
        assert!(
            cleaned.is_empty(),
            "심링크 폴더 안은 정리 대상이 아니다: {cleaned:?}"
        );
        assert_eq!(
            std::fs::read_to_string(outside_codex.join("hooks.json")).unwrap(),
            managed_hooks
        );
        assert_eq!(
            std::fs::read_to_string(outside_codex.join("config.toml")).unwrap(),
            managed_toml
        );
        assert_eq!(
            std::fs::read_to_string(outside_agents.join("hooks.json")).unwrap(),
            agents_json
        );
        assert!(is_symlink(&cwd.join(".codex")));
        assert!(is_symlink(&cwd.join(".agents")));
    }

    // 파일 심링크: 실제 폴더 안의 `hooks.json`·`config.toml`이 바깥 파일을 가리킨다.
    {
        let tmp = tempfile::tempdir().unwrap();
        let home = HomeEnv::isolated(&tmp.path().join("home"));
        let cwd = tmp.path().join("project");
        let outside = tmp.path().join("outside");
        std::fs::create_dir_all(cwd.join(".codex")).unwrap();
        std::fs::create_dir_all(cwd.join(".agents")).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(outside.join("codex_hooks.json"), managed_hooks).unwrap();
        std::fs::write(outside.join("config.toml"), managed_toml).unwrap();
        std::fs::write(outside.join("agents_hooks.json"), agents_json).unwrap();
        std::os::unix::fs::symlink(
            outside.join("codex_hooks.json"),
            cwd.join(".codex/hooks.json"),
        )
        .unwrap();
        std::os::unix::fs::symlink(outside.join("config.toml"), cwd.join(".codex/config.toml"))
            .unwrap();
        std::os::unix::fs::symlink(
            outside.join("agents_hooks.json"),
            cwd.join(".agents/hooks.json"),
        )
        .unwrap();

        let cleaned = cleanup_legacy_hooks(&home, &cwd).unwrap();
        assert!(
            cleaned.is_empty(),
            "심링크 파일은 정리 대상이 아니다: {cleaned:?}"
        );
        assert_eq!(
            std::fs::read_to_string(outside.join("codex_hooks.json")).unwrap(),
            managed_hooks
        );
        assert_eq!(
            std::fs::read_to_string(outside.join("config.toml")).unwrap(),
            managed_toml
        );
        assert_eq!(
            std::fs::read_to_string(outside.join("agents_hooks.json")).unwrap(),
            agents_json
        );
        for link in [
            ".codex/hooks.json",
            ".codex/config.toml",
            ".agents/hooks.json",
        ] {
            assert!(is_symlink(&cwd.join(link)), "{link} 링크는 그대로여야 한다");
        }
    }
}

// 잡는 결함: 스킬 폴더나 `SKILL.md`가 심링크일 때 제거가 링크를 따라가 바깥 파일을 지우거나 링크를 지운다.
#[test]
fn skill_uninstall_skips_symlinked_skill_dirs_and_files() {
    let tmp = tempfile::tempdir().unwrap();
    let home = HomeEnv::isolated(tmp.path());
    let root = skill_root_dir(&home, Harness::Claude);
    std::fs::create_dir_all(&root).unwrap();

    // 스킬 폴더 자체가 바깥 폴더로 가는 심링크.
    let outside_dir = tmp.path().join("outside_dir");
    std::fs::create_dir_all(&outside_dir).unwrap();
    std::fs::write(outside_dir.join("SKILL.md"), "outside dir skill").unwrap();
    std::os::unix::fs::symlink(&outside_dir, root.join(SKILL_DIR_NAME)).unwrap();

    // 실제 폴더 안의 SKILL.md가 바깥 파일로 가는 심링크.
    let outside_file = tmp.path().join("outside.md");
    std::fs::write(&outside_file, "outside file skill").unwrap();
    let orch = root.join(ORCHESTRATION_SKILL_DIR_NAME);
    std::fs::create_dir_all(&orch).unwrap();
    std::os::unix::fs::symlink(&outside_file, orch.join("SKILL.md")).unwrap();

    let removed = ergane_core::install::uninstall_skills(&home);
    assert!(removed.is_empty(), "심링크는 건너뛴다: {removed:?}");
    assert_eq!(
        std::fs::read_to_string(outside_dir.join("SKILL.md")).unwrap(),
        "outside dir skill"
    );
    assert_eq!(
        std::fs::read_to_string(&outside_file).unwrap(),
        "outside file skill"
    );
    assert!(is_symlink(&root.join(SKILL_DIR_NAME)));
    assert!(is_symlink(&orch.join("SKILL.md")));
}

fn claude_hook_cmd(home: &HomeEnv, event: &str) -> String {
    hook_command(home, Harness::Claude, event)
}

// 잡는 결함: 우리 훅과 사용자 훅이 한 매처에 섞여 있을 때 설치가 매처 전체(사용자 훅 포함)를 지운다.
#[test]
fn claude_install_keeps_user_hooks_in_mixed_matchers() {
    let tmp = tempfile::tempdir().unwrap();
    let home = HomeEnv::isolated(tmp.path());
    std::fs::create_dir_all(home.claude_dir()).unwrap();
    let path = hook_file_path(&home, Harness::Claude);
    let user_hook = json!({"type": "command", "command": "echo user-stop"});
    let old_ours =
        json!({"type": "command", "command": "/x/agentbridge-memory.js inject --event Stop"});
    std::fs::write(
        &path,
        serde_json::to_string_pretty(&json!({
            "hooks": {
                "Stop": [
                    { "matcher": "Bash", "timeout": 5, "hooks": [old_ours, user_hook] },
                    { "hooks": [old_ours] }
                ]
            }
        }))
        .unwrap(),
    )
    .unwrap();

    // 섞인 매처는 우리 훅만 걷고 속성·사용자 훅을 보존, 우리 훅만 있던 매처는 사라진다.
    ergane_core::install::install_hooks(&home, Harness::Claude).unwrap();
    let after_install: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(
        after_install["hooks"]["Stop"],
        json!([
            { "matcher": "Bash", "timeout": 5, "hooks": [user_hook] },
            { "hooks": [{ "type": "command", "command": claude_hook_cmd(&home, "Stop") }] }
        ])
    );
}

// 잡는 결함: 제거가 현재 우리 훅과 같은 매처에 있던 사용자 훅까지 지운다.
#[test]
fn claude_uninstall_keeps_user_hooks_in_mixed_matchers() {
    let tmp = tempfile::tempdir().unwrap();
    let home = HomeEnv::isolated(tmp.path());
    std::fs::create_dir_all(home.claude_dir()).unwrap();
    let path = hook_file_path(&home, Harness::Claude);
    let user_one = json!({"type": "command", "command": "echo user-one"});
    let user_two = json!({"type": "command", "command": "echo user-two"});
    let ours = json!({"type": "command", "command": claude_hook_cmd(&home, "Stop")});
    std::fs::write(
        &path,
        serde_json::to_string_pretty(&json!({
            "hooks": { "Stop": [
                { "matcher": "Bash", "hooks": [user_one] },
                { "matcher": "Edit", "hooks": [ours, user_two] },
                { "hooks": [ours] }
            ] }
        }))
        .unwrap(),
    )
    .unwrap();
    ergane_core::install::uninstall_hooks_and_rules(&home).unwrap();
    let after: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(
        after["hooks"],
        json!({ "Stop": [
            { "matcher": "Bash", "hooks": [user_one] },
            { "matcher": "Edit", "hooks": [user_two] }
        ] })
    );
}

// 잡는 결함: 깨진 설정의 백업을 못 만들었는데도 원본을 새 설치 JSON으로 덮어쓴다.
#[test]
fn broken_hook_config_is_not_overwritten_when_backup_cannot_be_created() {
    let now: u128 = 1_765_843_200_000;
    for harness in Harness::ALL {
        let tmp = tempfile::tempdir().unwrap();
        let home = HomeEnv::isolated(tmp.path());
        let path = hook_file_path(&home, harness);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "{not valid json").unwrap();
        // 백업 이름 자리를 미리 차지해 배타 생성이 실패하게 한다.
        let mut backup_name = path.file_name().unwrap().to_os_string();
        backup_name.push(format!(".broken.{now}.bak"));
        let backup = path.with_file_name(backup_name);
        std::fs::write(&backup, "someone else's file").unwrap();

        let res = install_hooks_with_clock(&home, harness, Some(now));
        assert!(res.is_err(), "{harness}: 백업 실패면 설치도 실패해야 한다");
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "{not valid json",
            "{harness}"
        );
        assert_eq!(
            std::fs::read_to_string(&backup).unwrap(),
            "someone else's file",
            "{harness}"
        );
        assert!(
            !codex_config_toml_path(&home).exists(),
            "{harness}: 뒤 단계가 돌면 안 된다"
        );
    }
}

// 잡는 결함: JSON 객체가 아닌 값(배열 등)도 깨진 설정처럼 원본을 잃으면 안 된다 — 백업이 남아야 한다.
#[test]
fn non_object_hook_config_is_backed_up_before_replacement() {
    let now: u128 = 1_765_843_200_000;
    let tmp = tempfile::tempdir().unwrap();
    let home = HomeEnv::isolated(tmp.path());
    let path = hook_file_path(&home, Harness::Claude);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, "[1,2,3]").unwrap();
    install_hooks_with_clock(&home, Harness::Claude, Some(now)).unwrap();
    let backup = path.with_file_name(format!("settings.json.broken.{now}.bak"));
    assert_eq!(std::fs::read_to_string(backup).unwrap(), "[1,2,3]");
}

// 잡는 결함: 인라인 주석·앞뒤 공백이 붙은 `[features]` 헤더를 못 알아봐 두 번째 절을 붙인다.
#[test]
fn codex_toml_recognizes_features_header_variants_and_never_adds_a_second_section() {
    for original in [
        "[features] # my comment\nweb_search = true\n",
        "  [features]  \nweb_search = true\n",
        "[ features ]\nweb_search = true\n",
        "[\"features\"]\nweb_search = true\n",
        "features.web_search = true\n",
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let home = HomeEnv::isolated(tmp.path());
        std::fs::create_dir_all(home.codex_dir()).unwrap();
        std::fs::write(codex_config_toml_path(&home), original).unwrap();
        ergane_core::install::install_hooks(&home, Harness::Codex).unwrap();
        assert_eq!(
            std::fs::read_to_string(codex_config_toml_path(&home)).unwrap(),
            original,
            "사용자 [features]가 있으면 파일을 그대로 둔다: {original:?}"
        );
    }
}

// 잡는 결함: 멀티라인 문자열 안의 `[features]` 글자를 절 헤더로 오인하고, 제거 때 사용자 문자열의 빈 줄을 합친다.
#[test]
fn codex_toml_ignores_headers_inside_multiline_strings_and_keeps_user_bytes_on_removal() {
    let user = "note = \"\"\"\nline1\n\n\n\nline2\n[features]\n\"\"\"\nother = '''\n\n\n\n# Ergane END\n'''\n";
    let tmp = tempfile::tempdir().unwrap();
    let home = HomeEnv::isolated(tmp.path());
    std::fs::create_dir_all(home.codex_dir()).unwrap();
    let toml = codex_config_toml_path(&home);
    std::fs::write(&toml, user).unwrap();

    // 문자열 안의 글자는 절이 아니므로 우리 블록이 실제로 붙는다.
    ergane_core::install::install_hooks(&home, Harness::Codex).unwrap();
    let installed = std::fs::read_to_string(&toml).unwrap();
    assert!(
        installed.starts_with(user),
        "사용자 본문은 그대로: {installed:?}"
    );
    assert!(installed.contains("# Ergane BEGIN\n[features]\nhooks = true\n# Ergane END\n"));
    assert!(ergane_core::install::is_hook_installed(
        &home,
        Harness::Codex
    ));

    // 제거는 우리 블록 줄만 걷고 사용자 문자열의 빈 줄 세 개를 그대로 둔다.
    ergane_core::install::uninstall_hooks_and_rules(&home).unwrap();
    let removed = std::fs::read_to_string(&toml).unwrap();
    assert!(
        removed.starts_with(user),
        "사용자 본문은 그대로: {removed:?}"
    );
    assert!(!removed.contains("# Ergane BEGIN"));
}

// 잡는 결함: 훅이 처음 정상 설치되거나 오류 기록 없이 수리돼도 화면이 상태 변화를 알 방법이 없다(hooks.changed 누락).
#[tokio::test]
async fn first_clean_install_and_repair_emit_hooks_changed_once() {
    let t = TestCore::start().await;
    let mut host = t.host().await;

    prepare_for_session(&t.core, Harness::Claude, None).await;
    host.next_event_named("hooks.changed", Duration::from_secs(2))
        .await
        .expect("오류 기록 없는 최초 설치도 hooks.changed를 내야 한다");

    prepare_for_session(&t.core, Harness::Claude, None).await;
    assert!(
        host.next_event_named("hooks.changed", Duration::from_millis(200))
            .await
            .is_none(),
        "바뀐 것이 없으면 이벤트도 없어야 한다"
    );

    host.request("install.repair", json!({ "harness": "codex" }))
        .await
        .unwrap();
    host.next_event_named("hooks.changed", Duration::from_secs(2))
        .await
        .expect("오류 기록 없는 최초 install.repair도 hooks.changed를 내야 한다");
}

// ─── 2-4 수정 라운드 2 ───

// 잡는 결함: 설치 전후 상태 비교가 `--version` 실행에 묶여, 설치본 실행 파일이 멈추면
// 세션 준비·수리가 설치 잠금을 쥔 채 멈춘다.
#[tokio::test]
async fn prepare_and_repair_do_not_wait_for_a_hanging_installed_exe_version() {
    let t = TestCore::start().await;
    let mut host = t.host().await;
    let exe = t.core.home().installed_exe();
    std::fs::create_dir_all(exe.parent().unwrap()).unwrap();
    std::fs::write(&exe, "#!/bin/sh\nexec sleep 30\n").unwrap();
    std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();

    tokio::time::timeout(
        Duration::from_secs(3),
        prepare_for_session(&t.core, Harness::Claude, None),
    )
    .await
    .expect("멈추는 --version 때문에 prepare_for_session이 막히면 안 된다");
    host.next_event_named("hooks.changed", Duration::from_secs(1))
        .await
        .expect("버전 조회 없이도 상태 변화 이벤트가 나가야 한다");

    tokio::time::timeout(
        Duration::from_secs(3),
        ergane_core::install::repair_harness(&t.core, Harness::Codex),
    )
    .await
    .expect("멈추는 --version 때문에 repair_harness가 막히면 안 된다")
    .unwrap();
}

// 잡는 결함: 현재 스킬 제거가 우리 표식 없는 같은 이름의 사용자 스킬 파일까지 지운다.
#[test]
fn skill_uninstall_keeps_same_name_user_skills_without_our_marker() {
    let tmp = tempfile::tempdir().unwrap();
    let home = HomeEnv::isolated(tmp.path());
    let root = skill_root_dir(&home, Harness::Claude);
    let user_cli = root.join(SKILL_DIR_NAME);
    std::fs::create_dir_all(&user_cli).unwrap();
    std::fs::write(user_cli.join("SKILL.md"), "# my own skill\n").unwrap();
    // 우리 스킬은 지워진다.
    let ours = root.join(ORCHESTRATION_SKILL_DIR_NAME);
    std::fs::create_dir_all(&ours).unwrap();
    std::fs::write(
        ours.join("SKILL.md"),
        render_skill_md(ORCHESTRATION_SKILL_DIR_NAME, &home.installed_exe(), true).unwrap(),
    )
    .unwrap();

    // 세부 파일 폴더에 사용자가 둔 파일도 남긴다.
    let user_ref = user_cli.join("references/mine.md");
    std::fs::create_dir_all(user_ref.parent().unwrap()).unwrap();
    std::fs::write(&user_ref, "# mine\n").unwrap();

    // 현재 본문과 다르고 표식도 없는 사용자 파일은 남긴다.
    let edited = root.join(CLEANUP_SKILL_DIR_NAME);
    std::fs::create_dir_all(&edited).unwrap();
    std::fs::write(edited.join("SKILL.md"), "# edited by user\n").unwrap();

    let removed = ergane_core::install::uninstall_skills(&home);
    assert_eq!(removed, vec![ours.join("SKILL.md")]);
    assert!(edited.join("SKILL.md").is_file());
    assert!(user_ref.is_file());
    assert_eq!(
        std::fs::read_to_string(user_cli.join("SKILL.md")).unwrap(),
        "# my own skill\n"
    );
    assert!(!ours.exists());
}

// 잡는 결함(spec/02 4.6): 세션을 띄울 때의 설치가 사용자 프로젝트 폴더에 훅·스킬·설정 파일을 만들거나 바꾼다.
#[tokio::test]
async fn prepare_for_session_never_writes_into_the_project_folder() {
    let t = TestCore::start().await;
    let project = t.home.path().join("project");
    std::fs::create_dir_all(project.join("src")).unwrap();
    std::fs::write(project.join("src/main.rs"), "fn main() {}\n").unwrap();
    std::fs::write(project.join("README.md"), "mine\n").unwrap();
    let before = collect_tree_snapshots(&project);
    let dirs_before = std::fs::read_dir(&project).unwrap().count();

    for harness in Harness::ALL {
        prepare_for_session(&t.core, harness, Some(&project)).await;
    }

    assert_eq!(collect_tree_snapshots(&project), before);
    assert_eq!(std::fs::read_dir(&project).unwrap().count(), dirs_before);
    // 설치 자체는 일어났다(전역 쪽에만).
    for harness in Harness::ALL {
        assert!(
            skill_file_path(t.core.home(), harness, SKILL_DIR_NAME).is_file(),
            "{harness}"
        );
    }
}

// 잡는 결함: CLI 경로가 바뀌었는데(옛 기억 폴더를 박은 정리 스킬) 같은 버전이라며 다시 쓰지 않아, 에이전트가 없는 폴더를 정리한다.
#[test]
fn cleanup_skill_is_rewritten_when_the_cli_path_changes() {
    let tmp = tempfile::tempdir().unwrap();
    let home = HomeEnv::isolated(tmp.path());
    let path = skill_file_path(&home, Harness::Claude, CLEANUP_SKILL_DIR_NAME);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let old = Path::new("/old/place/ergane/bin/ergane");
    std::fs::write(
        &path,
        render_skill_md(CLEANUP_SKILL_DIR_NAME, old, true).unwrap(),
    )
    .unwrap();

    ergane_core::install::install_skills(&home, Harness::Claude, true).unwrap();

    let body = std::fs::read_to_string(&path).unwrap();
    assert!(body.contains(&*home.installed_root().join("global").to_string_lossy()));
    assert!(!body.contains("/old/place"));
}

// 잡는 결함(spec/04 1절): 코디네이터를 끈 뒤에도 그 스킬이나 서브가 서브를 띄우는 글이 남는다. 켰는데 스킬이 없다.
#[tokio::test]
async fn coordinator_skill_follows_the_setting() {
    let t = TestCore::start().await;
    let mut h = t.host().await;
    let root = skill_root_dir(t.core.home(), Harness::Claude);
    let coordinator = root.join(COORDINATOR_SKILL_DIR_NAME);
    let subagents = root.join(SKILL_DIR_NAME).join("references/subagents.md");
    for on in [false, true, false] {
        h.request(
            "settings.set",
            json!({ "patch": { "experimental.coordinator": on } }),
        )
        .await
        .unwrap();
        prepare_for_session(&t.core, Harness::Claude, None).await;
        assert_eq!(coordinator.exists(), on);
        assert_eq!(
            std::fs::read_to_string(&subagents)
                .unwrap()
                .contains("--orchestrator"),
            on
        );
    }
}

// 잡는 결함(spec/04 1절): 새 버전에서 빠진 세부 파일이 남아 에이전트가 옛 규칙을 읽거나, 치우면서 사용자의 파일을 지운다.
#[test]
fn install_removes_only_our_references_that_are_no_longer_shipped() {
    let tmp = tempfile::tempdir().unwrap();
    let home = HomeEnv::isolated(tmp.path());
    let refs = skill_root_dir(&home, Harness::Claude)
        .join(SKILL_DIR_NAME)
        .join("references");
    std::fs::create_dir_all(&refs).unwrap();
    let marked = "# Old\n\n<!-- @ergane-skill-version 0.9.0 -->\n";
    let outside = tmp.path().join("outside.md");
    std::fs::write(&outside, marked).unwrap();
    std::fs::write(refs.join("dropped.md"), marked).unwrap();
    std::fs::write(refs.join("mine.md"), "# mine\n").unwrap();
    std::os::unix::fs::symlink(&outside, refs.join("linked.md")).unwrap();

    ergane_core::install::install_skills(&home, Harness::Claude, true).unwrap();

    assert!(!refs.join("dropped.md").exists());
    assert!(refs.join("mine.md").is_file());
    assert!(refs.join("linked.md").is_file() && outside.is_file());
    assert!(refs.join("subagents.md").is_file());
}

/// 발행된 AgentBridge 0.12.2가 남긴 모양의 저장 루트와 전역 설정을 만든다(태그 `v0.12.2`의 windowMarker·sessionOwner·hookInstaller).
fn agentbridge_fixture(home: &HomeEnv, repo: &Path) -> PathBuf {
    let old = home.installed_root().with_file_name("agentbridge");
    let ws = old.join("workspaces/app-1a2b");
    std::fs::create_dir_all(ws.join("sessions/s1")).unwrap();
    std::fs::create_dir_all(old.join("global/profiles/default")).unwrap();
    std::fs::write(old.join("global/profiles/default/index.md"), "목차").unwrap();
    std::fs::write(
        ws.join("workspace.json"),
        json!({ "workspaceId": "app-1a2b", "workspacePath": repo, "sessions": [] }).to_string(),
    )
    .unwrap();
    let base = old.parent().unwrap().display();
    std::fs::write(
        ws.join("ir.json"),
        format!(
            r#"{{"a":"{base}/agentbridge/attachments/s1/a.png","b":"{base}/agentbridge-other/x"}}"#
        ),
    )
    .unwrap();
    old
}

fn sh_git(dir: &Path, args: &[&str]) -> String {
    let out = std::process::Command::new("git")
        .args(["-c", "user.name=t", "-c", "user.email=t@t"])
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

// 잡는 결함: 옛 이름에서 넘어온 뒤 요약이 없어진 첨부 경로를 가리키거나, 격리 서브의 worktree·브랜치가 끊기거나, 옛 훅·규칙·스킬이
// 새것과 함께 남거나 남의 훅까지 지워진다. 옮긴 직후 끊기면(표시만 남은 상태) 남은 단계를 건너뛴다.
#[test]
fn self_install_moves_agentbridge_data_and_resumes_after_interruption() {
    for interrupted in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let home = HomeEnv::isolated(tmp.path());
        let repo = tmp.path().join("app");
        std::fs::create_dir_all(&repo).unwrap();
        sh_git(&repo, &["init", "-q"]);
        sh_git(&repo, &["commit", "-q", "--allow-empty", "-m", "a"]);
        let old = agentbridge_fixture(&home, &repo);
        let tree = old.join("workspaces/app-1a2b/trees/oak");
        let tree_arg = tree.to_string_lossy().into_owned();
        sh_git(
            &repo,
            &["worktree", "add", "-q", "-b", "agentbridge/oak", &tree_arg],
        );

        let claude = hook_file_path(&home, Harness::Claude);
        std::fs::create_dir_all(claude.parent().unwrap()).unwrap();
        std::fs::write(
            &claude,
            json!({ "hooks": { "Stop": [
                { "hooks": [{ "type": "command", "command": "echo mine" }] },
                { "hooks": [{ "type": "command", "command": "node /h/agentbridge/bin/agentbridge-memory.js inject --event Stop" }] }
            ] } })
            .to_string(),
        )
        .unwrap();
        let codex = hook_file_path(&home, Harness::Codex);
        std::fs::create_dir_all(home.codex_dir().join("rules")).unwrap();
        std::fs::write(
            &codex,
            r#"{"hooks":{"Stop":[{"hooks":[],"_agentbridge_managed":true}]}}"#,
        )
        .unwrap();
        let old_rules = home.codex_dir().join("rules/agentbridge.rules");
        std::fs::write(&old_rules, "x").unwrap();
        std::fs::write(
            codex_config_toml_path(&home),
            "a = 1\n# AgentBridge BEGIN\n[features]\nhooks = true\n# AgentBridge END\n",
        )
        .unwrap();
        let agy = hook_file_path(&home, Harness::Agy);
        std::fs::create_dir_all(agy.parent().unwrap()).unwrap();
        std::fs::write(&agy, r#"{"agentbridge-memory":{},"other":{}}"#).unwrap();
        let old_skill = skill_file_path(&home, Harness::Claude, "agentbridge-cli");
        std::fs::create_dir_all(old_skill.parent().unwrap()).unwrap();
        std::fs::write(
            &old_skill,
            "# x\n\n<!-- @agentbridge-skill-version 0.12.2 -->\n",
        )
        .unwrap();

        if interrupted {
            std::fs::write(old.join("migrate.json"), "{}").unwrap();
            std::fs::rename(&old, home.installed_root()).unwrap();
        }
        let exe = tmp.path().join("bundle/ergane");
        write_fake_exe(&exe, "0.13.0", 0, "new");
        assert_eq!(
            self_install(&home, &exe).unwrap(),
            SelfInstallOutcome::Installed
        );

        let root = home.installed_root();
        assert!(!old.exists() && !root.join("migrate.json").exists());
        assert_eq!(
            std::fs::read_to_string(root.join("global/profiles/default/index.md")).unwrap(),
            "목차"
        );
        let base = tmp.path().display();
        assert_eq!(
            std::fs::read_to_string(root.join("workspaces/app-1a2b/ir.json")).unwrap(),
            format!(
                r#"{{"a":"{base}/ergane/attachments/s1/a.png","b":"{base}/agentbridge-other/x"}}"#
            )
        );
        let tree = root.join("workspaces/app-1a2b/trees/oak");
        assert_eq!(sh_git(&tree, &["branch", "--show-current"]), "ergane/oak");
        assert!(!sh_git(&repo, &["worktree", "list", "--porcelain"]).contains("prunable"));

        let hooks: Value = serde_json::from_slice(&std::fs::read(&claude).unwrap()).unwrap();
        assert_eq!(
            hooks,
            json!({ "hooks": { "Stop": [{ "hooks": [{ "type": "command", "command": "echo mine" }] }] } })
        );
        assert!(!std::fs::read_to_string(&codex).unwrap().contains("managed"));
        assert!(!old_rules.exists() && !old_skill.exists());
        assert_eq!(
            std::fs::read_to_string(codex_config_toml_path(&home)).unwrap(),
            "a = 1\n"
        );
        let agy: Value = serde_json::from_slice(&std::fs::read(&agy).unwrap()).unwrap();
        assert_eq!(agy, json!({ "other": {} }));
    }
}

// 잡는 결함: 아직 다시 불러오지 않은 창이 옛 폴더에 쓰는 중에 옮겨 대화가 둘로 갈라진다. 반대로 끝난 창의 pid를 남이 다시 쓰면
// 영영 옮기지 못한다. 새 루트가 이미 있는데 덮거나 막는다.
#[test]
fn self_install_waits_for_live_agentbridge_windows_and_keeps_existing_root() {
    let me = std::process::id();
    let now = u64::try_from(
        SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_millis(),
    )
    .unwrap();
    for (file, key, at, expected) in [
        (
            "windows/1.json",
            "openedAt",
            now,
            SelfInstallOutcome::OldWindows,
        ),
        (
            "sessions/s1/owner.json",
            "acquiredAt",
            now,
            SelfInstallOutcome::OldWindows,
        ),
        (
            "windows/1.json",
            "openedAt",
            1000,
            SelfInstallOutcome::Installed,
        ),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let home = HomeEnv::isolated(tmp.path());
        let old = agentbridge_fixture(&home, tmp.path());
        let marker = old.join("workspaces/app-1a2b").join(file);
        std::fs::create_dir_all(marker.parent().unwrap()).unwrap();
        std::fs::write(&marker, json!({ "pid": me, key: at }).to_string()).unwrap();
        let exe = tmp.path().join("bundle/ergane");
        write_fake_exe(&exe, "0.13.0", 0, "new");
        assert_eq!(self_install(&home, &exe).unwrap(), expected, "{file} {at}");
        let waiting = expected == SelfInstallOutcome::OldWindows;
        assert_eq!(old.exists(), waiting);
        assert_eq!(home.installed_root().exists(), !waiting);
    }

    let tmp = tempfile::tempdir().unwrap();
    let home = HomeEnv::isolated(tmp.path());
    let old = agentbridge_fixture(&home, tmp.path());
    std::fs::create_dir_all(home.installed_root().join("global")).unwrap();
    let exe = tmp.path().join("bundle/ergane");
    write_fake_exe(&exe, "0.13.0", 0, "new");
    assert_eq!(
        self_install(&home, &exe).unwrap(),
        SelfInstallOutcome::Installed
    );
    assert!(old.join("global/profiles/default/index.md").exists());
    assert!(!home.installed_root().join("workspaces").exists());
}

// 잡는 결함: `~/agentbridge`를 다른 자리에 두고 링크로 쓰던 사람이 알림 없이 빈 상태로 시작한다. 링크가 가리키는 디스크가 빠져
// 있을 때 새로 시작해, 디스크를 다시 꽂아도 옮기지 않는다.
#[test]
fn self_install_moves_a_linked_agentbridge_root_and_stops_when_its_target_is_missing() {
    let tmp = tempfile::tempdir().unwrap();
    let home = HomeEnv::isolated(tmp.path());
    let old = agentbridge_fixture(&home, tmp.path());
    let elsewhere = tmp.path().join("disk/data");
    let unplugged = tmp.path().join("unplugged");
    std::fs::create_dir(tmp.path().join("disk")).unwrap();
    std::fs::rename(&old, &elsewhere).unwrap();
    std::os::unix::fs::symlink("disk/data", &old).unwrap();
    let exe = tmp.path().join("bundle/ergane");
    write_fake_exe(&exe, "0.13.0", 0, "new");

    std::fs::rename(tmp.path().join("disk"), &unplugged).unwrap();
    assert!(self_install(&home, &exe).is_err());
    assert!(old.is_symlink() && !home.installed_root().exists());

    std::fs::rename(&unplugged, tmp.path().join("disk")).unwrap();
    assert_eq!(
        self_install(&home, &exe).unwrap(),
        SelfInstallOutcome::Installed
    );
    assert!(!old.is_symlink());
    assert!(
        home.installed_root()
            .join("global/profiles/default/index.md")
            .exists()
    );
    assert!(elsewhere.join("bin/ergane").exists());
}

// 잡는 결함: 하니스 설정 파일 하나를 고치지 못하면 나머지 하니스의 옛 훅이 남고 다시 시도하지 않는다. 다시 할 때 그사이
// 설치한 새 훅까지 걷는다.
#[test]
fn self_install_cleans_the_other_harnesses_when_one_fails_and_retries_only_old_names() {
    let tmp = tempfile::tempdir().unwrap();
    let home = HomeEnv::isolated(tmp.path());
    agentbridge_fixture(&home, tmp.path());
    let claude = hook_file_path(&home, Harness::Claude);
    std::fs::create_dir_all(claude.parent().unwrap()).unwrap();
    std::fs::write(
        &claude,
        r#"{"hooks":{"Stop":[{"hooks":[{"type":"command","command":"node /h/agentbridge/bin/agentbridge-memory.js inject"}]}]}}"#,
    )
    .unwrap();
    let agy = hook_file_path(&home, Harness::Agy);
    std::fs::create_dir_all(agy.parent().unwrap()).unwrap();
    std::fs::write(&agy, r#"{"agentbridge-memory":{}}"#).unwrap();
    let exe = tmp.path().join("bundle/ergane");
    write_fake_exe(&exe, "0.13.0", 0, "new");

    let lock = |mode| {
        std::fs::set_permissions(
            claude.parent().unwrap(),
            std::fs::Permissions::from_mode(mode),
        )
        .unwrap();
    };
    lock(0o555);
    assert_eq!(
        self_install(&home, &exe).unwrap(),
        SelfInstallOutcome::Installed
    );
    lock(0o755);
    assert_eq!(std::fs::read_to_string(&agy).unwrap(), "{}");
    let log = std::fs::read_to_string(home.installed_root().join("logs/core.log")).unwrap();
    assert!(log.contains(&*claude.to_string_lossy()), "{log}");

    install_hooks(&home, Harness::Agy).unwrap();
    let installed = std::fs::read_to_string(&agy).unwrap();
    assert_eq!(
        self_install(&home, &exe).unwrap(),
        SelfInstallOutcome::Unchanged
    );
    assert_eq!(std::fs::read_to_string(&claude).unwrap(), "{}");
    assert_eq!(std::fs::read_to_string(&agy).unwrap(), installed);
    assert!(!home.installed_root().join("migrate.json").exists());
}
