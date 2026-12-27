//! 사용자 실행 인자에서 금지 인자를 걸러낸다(spec/03 3.4절, spec/02 2.3절).

use serde::{Deserialize, Serialize};

use crate::core::{Core, NewNotice};
use crate::harness::Harness;
use crate::protocol::{NoticeKind, Text};
use crate::registry::Registry;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ValueKind {
    /// 다음 원소를 반드시 값으로 가진다.
    Value,
    /// 다음 원소가 `-`로 시작하지 않을 때만 값으로 가진다.
    Optional,
    /// 값을 받지 않는 플래그다.
    None,
}

/// 사용자 실행 인자를 거른 결과.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct FilteredLaunchArgs {
    /// 기동 인자 맨 앞에 붙일 허용 인자.
    pub kept: Vec<String>,
    /// 원래 순서대로 모은 제외 인자(알림·로그용).
    pub dropped: Vec<String>,
}

fn deny_rule(harness: Harness, opt: &str) -> Option<ValueKind> {
    match harness {
        Harness::Claude => match opt {
            "--session-id" | "--model" | "--effort" => Some(ValueKind::Value),
            "-r" | "--resume" | "--from-pr" | "--teleport" | "--cloud" | "--remote" | "-w"
            | "--worktree" => Some(ValueKind::Optional),
            "-c"
            | "--continue"
            | "--fork-session"
            | "--no-session-persistence"
            | "-p"
            | "--print"
            | "--desktop"
            | "--bg"
            | "--background" => Some(ValueKind::None),
            _ => None,
        },
        Harness::Codex => match opt {
            "-m" | "--model" | "--local-provider" | "-C" | "--cd" | "--remote" => {
                Some(ValueKind::Value)
            }
            "--oss" | "--worktree" => Some(ValueKind::None),
            _ => None,
        },
        Harness::Agy => match opt {
            "--conversation"
            | "-p"
            | "--print"
            | "--prompt"
            | "-i"
            | "--prompt-interactive"
            | "--model"
            | "--effort" => Some(ValueKind::Value),
            "-c" | "--continue" | "--remote-agent" => Some(ValueKind::None),
            _ => None,
        },
        Harness::Opencode => match opt {
            "-s" | "--session" | "-p" | "--prompt" | "--server" => Some(ValueKind::Value),
            "-c" | "--continue" | "--standalone" => Some(ValueKind::None),
            _ => None,
        },
        Harness::Hermes => match opt {
            "-r" | "--resume" | "-q" | "--query" | "--query-file" | "-z" | "--oneshot"
            | "--format" | "--in" | "-p" | "--profile" | "-m" | "--model" | "--provider"
            | "--reasoning" | "-t" | "--toolsets" | "-s" | "--skills" => Some(ValueKind::Value),
            "-c" | "--continue" => Some(ValueKind::Optional),
            "--create-if-missing"
            | "-Q"
            | "--quiet"
            | "-w"
            | "--worktree"
            | "--safe-mode"
            | "--ignore-user-config"
            | "--yolo" => Some(ValueKind::None),
            _ => None,
        },
    }
}

fn is_codex_denied_config_key(key: &str) -> bool {
    matches!(
        key,
        "model"
            | "model_reasoning_effort"
            | "model_provider"
            | "sandbox_workspace_write.writable_roots"
    )
}

fn extract_config_key(raw_value: &str) -> &str {
    match raw_value.find('=') {
        Some(eq) => raw_value[..eq].trim(),
        None => raw_value.trim(),
    }
}

/// 사용자 실행 인자에서 Ergane가 정하는 옵션·설정 키·위치 인자를 걸러낸다(spec/02 2.3절).
pub fn filter_launch_args<S: AsRef<str>>(harness: Harness, args: &[S]) -> FilteredLaunchArgs {
    let mut kept = Vec::new();
    let mut dropped = Vec::new();
    let mut prev_kept_opt_without_eq = false;
    let mut i = 0;

    while i < args.len() {
        let a = args[i].as_ref();

        if a == "--" {
            dropped.extend(args[i..].iter().map(|s| s.as_ref().to_owned()));
            break;
        }

        if a.starts_with('-') {
            if harness == Harness::Codex {
                if a == "-c" || a == "--config" {
                    if i + 1 < args.len() {
                        let val = args[i + 1].as_ref();
                        let target = if is_codex_denied_config_key(extract_config_key(val)) {
                            &mut dropped
                        } else {
                            &mut kept
                        };
                        target.push(a.to_owned());
                        target.push(val.to_owned());
                        i += 2;
                    } else {
                        kept.push(a.to_owned());
                        i += 1;
                    }
                    prev_kept_opt_without_eq = false;
                    continue;
                }
                if (a.starts_with("-c") && a.len() > 2) || a.starts_with("--config=") {
                    let val = a
                        .strip_prefix("--config=")
                        .unwrap_or_else(|| &a["-c".len()..]);
                    let target = if is_codex_denied_config_key(extract_config_key(val)) {
                        &mut dropped
                    } else {
                        &mut kept
                    };
                    target.push(a.to_owned());
                    i += 1;
                    prev_kept_opt_without_eq = false;
                    continue;
                }
            }

            let (name, has_eq) = match a.find('=') {
                Some(eq_idx) => (&a[..eq_idx], true),
                None => (a, false),
            };

            if let Some(rule) = deny_rule(harness, name) {
                dropped.push(a.to_owned());
                if !has_eq && i + 1 < args.len() {
                    let next = args[i + 1].as_ref();
                    if rule == ValueKind::Value
                        || (rule == ValueKind::Optional && !next.starts_with('-'))
                    {
                        dropped.push(next.to_owned());
                        i += 2;
                        prev_kept_opt_without_eq = false;
                        continue;
                    }
                }
                i += 1;
                prev_kept_opt_without_eq = false;
                continue;
            }

            kept.push(a.to_owned());
            prev_kept_opt_without_eq = !has_eq;
            i += 1;
            continue;
        }

        if prev_kept_opt_without_eq {
            kept.push(a.to_owned());
        } else {
            dropped.push(a.to_owned());
        }
        prev_kept_opt_without_eq = false;
        i += 1;
    }

    FilteredLaunchArgs { kept, dropped }
}

/// 제외된 실행 인자가 있으면 로그를 남기고 화면마다 한 번 알림을 보낸다(spec/02 2.3절). 알림은 하니스당 하나이고
/// 뺀 인자가 바뀌면 그 문구로 바뀐다. 뺀 것이 없으면 거둔다(spec/03 5.5절).
pub fn notify_dropped(core: &Core, harness: Harness, dropped: &[String]) {
    let key = format!("launch-args-dropped:{harness}");
    if dropped.is_empty() {
        core.set_standing_notice(&key, None);
        return;
    }
    let joined = dropped.join(" ");
    tracing::info!(%harness, dropped = %joined, "launchArgs에서 금지 인자를 제외했다");
    core.set_standing_notice(
        &key,
        Some(NewNotice {
            kind: NoticeKind::LaunchArgsDropped,
            harness: Some(harness),
            message: format!(
                "{harness} 실행 인자 중 {joined}는 Ergane가 정하는 값이라 빼고 띄웠다."
            ),
            text: Text::new(
                "launch-args.dropped",
                [("harness", harness.to_string()), ("args", joined)],
            ),
            actions: vec![],
        }),
    );
}

/// 설정이 바뀐 뒤 이미 떠 있는 `launch-args-dropped` 알림을 하니스별로 새 설정에 맞춘다(spec/03 5.5절): 금지 인자가 빠졌으면
/// 거두고, 뺀 인자가 바뀌었으면 그 문구로 바꾼다. 알림이 없는 하니스는 건드리지 않는다. 알림은 세션을 띄울 때 낸다.
pub fn sync_dropped_notices(core: &Core) {
    let settings = core.settings();
    let standing = core.standing_notices();
    for harness in Harness::ALL {
        let has_notice = standing
            .iter()
            .any(|n| n.kind == NoticeKind::LaunchArgsDropped && n.harness == Some(harness));
        if has_notice {
            let filtered = filter_launch_args(harness, settings.launch_args(harness));
            notify_dropped(core, harness, &filtered.dropped);
        }
    }
}

/// 현재 설정의 `launchArgs.<harness>`를 읽어 금지 인자를 거르고, 빠진 인자가 있으면 알린다.
pub fn filter_for_session(core: &Core, harness: Harness) -> Vec<String> {
    let settings = core.settings();
    let raw = settings.launch_args(harness);
    let filtered = filter_launch_args(harness, raw);
    notify_dropped(core, harness, &filtered.dropped);
    filtered.kept
}

pub fn register(_r: &mut Registry) {}

#[cfg(test)]
mod tests {
    use super::*;

    // 잡는 결함: 금지 인자를 설정에서 고치거나 지워도 옛 알림이 남고, 고칠 때마다 알림이 하나씩 쌓인다.
    #[tokio::test]
    async fn dropped_notice_is_one_per_harness_and_cleared() {
        let home = tempfile::Builder::new()
            .prefix("ab")
            .tempdir_in("/tmp")
            .unwrap();
        let core = Core::start_in_process(home.path(), false).await.unwrap();
        let args = |s: &[&str]| s.iter().map(|a| (*a).to_owned()).collect::<Vec<_>>();

        notify_dropped(&core, Harness::Claude, &args(&["--model", "a"]));
        notify_dropped(&core, Harness::Claude, &args(&["--resume", "b"]));
        notify_dropped(&core, Harness::Codex, &args(&["--model", "c"]));
        let notices = core.standing_notices();
        assert_eq!(notices.len(), 2, "하니스당 하나");
        assert!(
            notices
                .iter()
                .any(|n| n.harness == Some(Harness::Claude) && n.message.contains("--resume b"))
        );
        assert!(!notices.iter().any(|n| n.message.contains("--model a")));

        notify_dropped(&core, Harness::Claude, &[]);
        let notices = core.standing_notices();
        assert_eq!(notices.len(), 1, "뺀 것이 없으면 그 하니스 알림을 거둔다");
        assert_eq!(notices[0].harness, Some(Harness::Codex));
    }

    // 잡는 결함(F2-4): 설정에서 금지 인자를 지우거나 바꿔도 `launch-args-dropped` 상시 알림이 다음 세션을 띄울 때까지 남아, 그 사이
    // 붙는 화면이 옛 알림을 받는다(spec/03 5.5절: 설정에서 금지 인자가 빠지면 거둔다).
    // 기존 시험은 알림 함수를 직접 불러 설정 갱신 경로를 지나지 않는다. 기대값: 설정 파일을 고친 뒤 다시 읽은 직후의 상시 알림 목록.
    #[tokio::test]
    async fn settings_change_syncs_the_dropped_notice_without_a_launch() {
        let home = tempfile::Builder::new()
            .prefix("ab")
            .tempdir_in("/tmp")
            .unwrap();
        let core = Core::start_in_process(home.path(), false).await.unwrap();
        let write = |args: &str| {
            let path = core.paths().settings_json();
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, format!(r#"{{"launchArgs.claude": {args}}}"#)).unwrap();
        };
        let dropped_messages = || {
            core.standing_notices()
                .into_iter()
                .filter(|n| n.kind == NoticeKind::LaunchArgsDropped)
                .map(|n| n.message)
                .collect::<Vec<_>>()
        };

        write(r#"["--model","a"]"#);
        crate::settings::reload(&core).await;
        filter_for_session(&core, Harness::Claude);
        assert_eq!(dropped_messages().len(), 1);

        write(r#"["--resume","b"]"#);
        crate::settings::reload(&core).await;
        let messages = dropped_messages();
        assert_eq!(messages.len(), 1);
        assert!(messages[0].contains("--resume b") && !messages[0].contains("--model a"));

        write("[]");
        crate::settings::reload(&core).await;
        assert!(
            dropped_messages().is_empty(),
            "금지 인자를 지웠는데 알림이 남았다"
        );
    }

    #[test]
    fn filters_denied_options_values_and_positionals() {
        // 허용 옵션과 값은 보존하고 필수·선택·무인자 금지 옵션과 `--` 뒤는 모두 뺀다.
        let r = filter_launch_args(
            Harness::Claude,
            &[
                "--remote-control",
                "--add-dir",
                "/x",
                "--model",
                "opus",
                "--model=sonnet",
                "--resume",
                "abc",
                "--resume",
                "-c",
                "orphan",
                "--",
                "hi",
                "--after",
            ],
        );
        assert_eq!(r.kept, vec!["--remote-control", "--add-dir", "/x"]);
        assert_eq!(
            r.dropped,
            vec![
                "--model",
                "opus",
                "--model=sonnet",
                "--resume",
                "abc",
                "--resume",
                "-c",
                "orphan",
                "--",
                "hi",
                "--after",
            ]
        );
    }

    #[test]
    fn filters_codex_config_keys_across_four_forms() {
        let denied = [
            "-c",
            "model=\"o3\"",
            "-cmodel_provider=x",
            "--config",
            "model_reasoning_effort=high",
            "--config=sandbox_workspace_write.writable_roots=[\"/a\"]",
        ];
        let r = filter_launch_args(Harness::Codex, &denied);
        assert!(r.kept.is_empty());
        assert_eq!(r.dropped, denied);

        let allowed = [
            "resume",
            "-s",
            "workspace-write",
            "-c",
            "model_verbosity=\"low\"",
            "-cshell_environment_policy.inherit=all",
            "--config=approval_policy=\"on-request\"",
            "-c",
        ];
        let r = filter_launch_args(Harness::Codex, &allowed);
        assert_eq!(
            r.kept,
            vec![
                "-s",
                "workspace-write",
                "-c",
                "model_verbosity=\"low\"",
                "-cshell_environment_policy.inherit=all",
                "--config=approval_policy=\"on-request\"",
                "-c",
            ]
        );
        assert_eq!(r.dropped, vec!["resume"]);
    }

    #[test]
    fn filters_agy_denied_options() {
        let r = filter_launch_args(
            Harness::Agy,
            &[
                "--effort",
                "high",
                "-i",
                "go",
                "--conversation=c1",
                "--continue",
                "--remote-control",
            ],
        );
        assert_eq!(r.kept, vec!["--remote-control"]);
        assert_eq!(
            r.dropped,
            vec![
                "--effort",
                "high",
                "-i",
                "go",
                "--conversation=c1",
                "--continue"
            ]
        );
    }
}
