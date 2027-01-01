//! 사용자 실행 인자에서 금지 인자를 걸러낸다(spec/03 3.4절, spec/02 2.3절).

use serde::{Deserialize, Serialize};

use crate::core::{Core, NewNotice};
use crate::error::CoreError;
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

/// 옵션의 다른 이름과 긴 이름. 옵션은 늘 긴 이름으로 견준다.
fn aliases(harness: Harness) -> &'static [(&'static str, &'static str)] {
    match harness {
        Harness::Claude => &[
            ("-c", "--continue"),
            ("-d", "--debug"),
            ("-n", "--name"),
            ("-p", "--print"),
            ("-r", "--resume"),
            ("-w", "--worktree"),
            ("--allowed-tools", "--allowedTools"),
            ("--disallowed-tools", "--disallowedTools"),
            ("--background", "--bg"),
        ],
        Harness::Codex => &[
            ("-a", "--ask-for-approval"),
            ("-c", "--config"),
            ("-C", "--cd"),
            ("-i", "--image"),
            ("-m", "--model"),
            ("-p", "--profile"),
            ("-s", "--sandbox"),
            ("--yolo", "--dangerously-bypass-approvals-and-sandbox"),
        ],
        Harness::Agy => &[
            ("-c", "--continue"),
            ("-i", "--prompt-interactive"),
            ("-p", "--print"),
            ("--prompt", "--print"),
            ("-r", "--conversation"),
            ("--resume", "--conversation"),
        ],
        Harness::Opencode => &[
            ("-c", "--continue"),
            ("-p", "--prompt"),
            ("-s", "--session"),
        ],
        Harness::Hermes => &[
            ("-c", "--continue"),
            ("-m", "--model"),
            ("-p", "--profile"),
            ("-q", "--query"),
            ("-Q", "--quiet"),
            ("-r", "--resume"),
            ("-s", "--skills"),
            ("-t", "--toolsets"),
            ("-v", "--verbose"),
            ("-w", "--worktree"),
            ("-z", "--oneshot"),
            ("--tui-native", "--native"),
        ],
    }
}

fn long_name(harness: Harness, name: &str) -> Option<&'static str> {
    aliases(harness)
        .iter()
        .find(|(alias, _)| *alias == name)
        .map(|(_, long)| *long)
}

/// `-`로 시작하는 원소의 옵션 이름(긴 이름)과, 원소에 붙어 온 값(`--x=v`, `-xv`).
fn option_name(harness: Harness, token: &str) -> (String, Option<&str>) {
    let split = |t| match str::split_once(t, '=') {
        Some((name, value)) => (name, Some(value)),
        None => (t, None),
    };
    let named = |name: &str| long_name(harness, name).unwrap_or(name).to_owned();
    // agy(Go flag)는 `-`와 `--`를 가리지 않고 값을 붙여 쓰지 않는다.
    if harness == Harness::Agy {
        let (body, value) = split(token.trim_start_matches('-'));
        let dashes = if body.len() == 1 { "-" } else { "--" };
        return (named(&format!("{dashes}{body}")), value);
    }
    if !token.starts_with("--")
        && let Some((short, rest)) = token.split_at_checked(2)
        && !rest.is_empty()
        && let Some(long) = long_name(harness, short)
    {
        return (
            long.to_owned(),
            Some(rest.strip_prefix('=').unwrap_or(rest)),
        );
    }
    let (name, value) = split(token);
    (named(name), value)
}

fn deny_rule(harness: Harness, name: &str) -> Option<ValueKind> {
    match harness {
        Harness::Claude => match name {
            "--session-id" | "--model" | "--effort" => Some(ValueKind::Value),
            "--resume" | "--from-pr" | "--teleport" | "--cloud" | "--remote" | "--worktree" => {
                Some(ValueKind::Optional)
            }
            "--continue"
            | "--fork-session"
            | "--no-session-persistence"
            | "--print"
            | "--desktop"
            | "--bg" => Some(ValueKind::None),
            _ => None,
        },
        Harness::Codex => match name {
            "--model" | "--local-provider" | "--cd" | "--remote" => Some(ValueKind::Value),
            "--oss" | "--worktree" => Some(ValueKind::None),
            _ => None,
        },
        Harness::Agy => match name {
            "--conversation" | "--print" | "--prompt-interactive" | "--model" | "--effort" => {
                Some(ValueKind::Value)
            }
            "--continue" | "--remote-agent" => Some(ValueKind::None),
            _ => None,
        },
        Harness::Opencode => match name {
            "--session" | "--prompt" | "--server" => Some(ValueKind::Value),
            "--continue" | "--standalone" => Some(ValueKind::None),
            _ => None,
        },
        Harness::Hermes => match name {
            "--resume" | "--query" | "--query-file" | "--oneshot" | "--format" | "--in"
            | "--model" | "--provider" | "--reasoning" | "--toolsets" | "--skills" => {
                Some(ValueKind::Value)
            }
            "--continue" => Some(ValueKind::Optional),
            "--create-if-missing"
            | "--quiet"
            | "--worktree"
            | "--safe-mode"
            | "--ignore-user-config"
            | "--yolo" => Some(ValueKind::None),
            _ => None,
        },
    }
}

/// 설정에서는 빼지만 `--args`에서는 받는 옵션. 대화를 만들 때 싣는다(`adapter::hermes::split_args`).
fn session_only(harness: Harness, name: &str) -> bool {
    harness == Harness::Hermes && matches!(name, "--toolsets" | "--skills" | "--yolo")
}

/// 두 번 쓰면 값이 쌓이는 옵션. 설정과 `--args`에 둘 다 있으면 둘 다 붙인다.
fn repeatable(harness: Harness, name: &str) -> bool {
    match harness {
        Harness::Claude => matches!(
            name,
            "--add-dir"
                | "--allowedTools"
                | "--betas"
                | "--disallowedTools"
                | "--file"
                | "--mcp-config"
                | "--plugin-dir"
                | "--plugin-url"
                | "--tools"
        ),
        Harness::Codex => matches!(name, "--add-dir" | "--disable" | "--enable" | "--image"),
        Harness::Agy => name == "--add-dir",
        Harness::Opencode => false,
        Harness::Hermes => name == "--skills",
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

/// 옵션 하나와 그 값, 또는 옵션에 딸리지 않은 원소(위치 인자, `--`와 그 뒤).
pub(crate) struct Unit<'a> {
    /// 긴 이름. 옵션에 딸리지 않으면 `None`.
    pub name: Option<String>,
    pub tokens: Vec<&'a str>,
    inline: Option<&'a str>,
}

impl<'a> Unit<'a> {
    pub fn value(&self) -> Option<&'a str> {
        self.inline.or_else(|| self.tokens.get(1).copied())
    }
}

/// 인자 목록을 옵션 단위로 읽는다. 금지 옵션은 정해진 만큼, 그 밖의 옵션은 다음 원소가 `-`로 시작하지 않을 때 값으로
/// 갖는다.
pub(crate) fn units<S: AsRef<str>>(harness: Harness, args: &[S]) -> Vec<Unit<'_>> {
    let mut out = vec![];
    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_ref();
        i += 1;
        if a == "--" {
            out.push(Unit {
                name: None,
                tokens: args[i - 1..].iter().map(AsRef::as_ref).collect(),
                inline: None,
            });
            break;
        }
        if !a.starts_with('-') {
            out.push(Unit {
                name: None,
                tokens: vec![a],
                inline: None,
            });
            continue;
        }
        let (name, inline) = option_name(harness, a);
        let mut tokens = vec![a];
        if inline.is_none()
            && let Some(next) = args.get(i).map(AsRef::as_ref)
        {
            let plain = !next.starts_with('-');
            let takes = match deny_rule(harness, &name) {
                Some(ValueKind::Value) => true,
                Some(ValueKind::Optional) => plain,
                Some(ValueKind::None) => false,
                None => plain || (harness == Harness::Codex && name == "--config"),
            };
            if takes {
                tokens.push(next);
                i += 1;
            }
        }
        out.push(Unit {
            name: Some(name),
            tokens,
            inline,
        });
    }
    out
}

/// 설정의 실행 인자에서 Ergane가 정하는 옵션·설정 키·위치 인자를 걸러낸다(spec/02 2.3절).
pub fn filter_launch_args<S: AsRef<str>>(harness: Harness, args: &[S]) -> FilteredLaunchArgs {
    filter(harness, args, false)
}

/// `session`이면 `--args`의 인자다.
fn filter<S: AsRef<str>>(harness: Harness, args: &[S], session: bool) -> FilteredLaunchArgs {
    let mut out = FilteredLaunchArgs::default();
    for unit in units(harness, args) {
        let denied = match &unit.name {
            None => true,
            Some(name) => {
                deny_rule(harness, name).is_some() && !(session && session_only(harness, name))
                    || (harness == Harness::Codex
                        && name == "--config"
                        && unit
                            .value()
                            .is_some_and(|v| is_codex_denied_config_key(extract_config_key(v))))
            }
        };
        let target = if denied {
            &mut out.dropped
        } else {
            &mut out.kept
        };
        target.extend(unit.tokens.iter().map(|t| (*t).to_owned()));
    }
    out
}

/// 설정과 `--args`가 겹쳤는지 가르는 이름. 여러 번 쓸 수 있는 옵션은 겹치지 않는다. codex의 `-c`는 설정 키까지 본다.
fn same_as(harness: Harness, unit: &Unit) -> Option<String> {
    let name = unit.name.as_deref()?;
    if repeatable(harness, name) {
        return None;
    }
    if harness == Harness::Codex && name == "--config" {
        let key = unit.value().map(extract_config_key).unwrap_or_default();
        return Some(format!("{name} {key}"));
    }
    Some(name.to_owned())
}

/// 설정의 인자 뒤에 세션의 인자(`--args`)를 붙인다. 같은 옵션이 두 곳에 있으면 설정의 것을 뺀다(spec/02 2.3절).
fn merge(harness: Harness, settings: &[String], session: &[String]) -> Vec<String> {
    let taken: Vec<String> = units(harness, session)
        .iter()
        .filter_map(|u| same_as(harness, u))
        .collect();
    units(harness, settings)
        .iter()
        .filter(|u| same_as(harness, u).is_none_or(|name| !taken.contains(&name)))
        .flat_map(|u| u.tokens.iter().map(|t| (*t).to_owned()))
        .chain(session.iter().cloned())
        .collect()
}

/// `--args`의 문자열을 인자 목록으로 만든다. 셸처럼 공백으로 나누고 따옴표를 푼다. 치환은 하지 않는다. 금지 인자가
/// 있으면 빼지 않고 거절한다(spec/02 2.3절).
pub fn parse_session_args(harness: Harness, raw: &str) -> Result<Vec<String>, CoreError> {
    let args = ergane_platform::shell::split(raw)
        .ok_or_else(|| CoreError::invalid("--args의 따옴표가 닫히지 않았다"))?;
    let refused = filter(harness, &args, true).dropped;
    let Some(first) = refused.first() else {
        return Ok(args);
    };
    let why = if first.starts_with('-') && first != "--" {
        "Ergane가 정하는 값이라 받지 않는다. 모델과 effort는 agent start의 --model · --effort로 정한다."
    } else {
        "옵션에 딸리지 않은 값은 받지 않는다."
    };
    Err(CoreError::invalid(format!(
        "{harness}의 --args에 넣을 수 없는 인자다: {}. {why}",
        refused.join(" ")
    )))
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

/// 세션에 붙일 사용자 인자: 현재 설정의 `launchArgs.<harness>`에서 금지 인자를 빼고(빠진 것은 알린다) 그 세션의
/// `--args`를 합친다.
pub fn filter_for_session(core: &Core, harness: Harness, session: &[String]) -> Vec<String> {
    let settings = core.settings();
    let filtered = filter_launch_args(harness, settings.launch_args(harness));
    notify_dropped(core, harness, &filtered.dropped);
    let session = filter(harness, session, true).kept;
    merge(harness, &filtered.kept, &session)
}

pub fn register(_r: &mut Registry) {}

#[cfg(test)]
mod tests {
    use super::*;

    // 잡는 결함: 설정과 `--args`에 같은 옵션이 남아 하니스가 뜨지 않거나(codex는 `-s`가 두 번이면 끝난다), 겹치지 않는
    // 설정 옵션(`--remote-control`, `--add-dir`, 키가 다른 `-c`)이 함께 사라진다. agy에서 `-`를 하나만 쓴 금지 인자가
    // 통과한다. 기대값 출처: spec/02 2.3절.
    #[test]
    fn session_args_replace_only_the_same_option() {
        let v = |s: &str| s.split(' ').map(str::to_owned).collect::<Vec<_>>();
        assert_eq!(
            merge(
                Harness::Codex,
                &v("-s read-only --search -c a=1 -c b=1 --add-dir /s"),
                &v("--sandbox=workspace-write -ca=2 --add-dir /a")
            ),
            v("--search -c b=1 --add-dir /s --sandbox=workspace-write -ca=2 --add-dir /a")
        );
        assert_eq!(
            merge(
                Harness::Claude,
                &v("--remote-control --permission-mode plan"),
                &v("--add-dir /a --permission-mode auto")
            ),
            v("--remote-control --add-dir /a --permission-mode auto")
        );
        assert!(parse_session_args(Harness::Agy, "-model x").is_err());
    }

    // 잡는 결함: 금지 인자를 설정에서 고치거나 지워도 옛 알림이 남고, 고칠 때마다 알림이 하나씩 쌓인다.
    #[tokio::test]
    async fn dropped_notice_is_one_per_harness_and_cleared() {
        let home = tempfile::Builder::new()
            .prefix("ab")
            .tempdir_in(ergane_platform::testing::short_tmp())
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
            .tempdir_in(ergane_platform::testing::short_tmp())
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
        filter_for_session(&core, Harness::Claude, &[]);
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
