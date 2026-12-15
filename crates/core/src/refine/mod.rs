//! 요약 후보 정책, 격리 HOME과 헤드리스 정제 실행.

mod home;

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{
    LazyLock,
    atomic::{AtomicUsize, Ordering},
};
use std::time::{Duration, SystemTime};

use regex::Regex;
use serde_json::Value;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::process::Child;
use tokio::sync::Mutex;

use crate::contracts::UsageView;
use crate::core::{Core, NewNotice, NoticeTarget};
use crate::harness::Harness;
use crate::ir::{self, Body};
use crate::protocol::{ContextRefineResult, NoticeKind, RefineOutcome};
use crate::registry::{BoxFuture, Registry};
use crate::settings::{RefinePolicy, SettingsValues};

pub fn register(_r: &mut Registry) {}

const LIMIT: Duration = Duration::from_secs(60);
const MAX_OUTPUT: usize = 1024 * 1024;

pub(crate) trait Runner: Send + Sync {
    fn run<'a>(
        &'a self,
        core: &'a Core,
        harness: Harness,
        cwd: &'a Path,
        prompt: &'a str,
    ) -> BoxFuture<'a, Result<String, RefineOutcome>>;
}

#[derive(Default)]
pub(crate) struct Headless {
    agy: Mutex<()>,
    codex: Mutex<()>,
}

impl Runner for Headless {
    fn run<'a>(
        &'a self,
        core: &'a Core,
        harness: Harness,
        cwd: &'a Path,
        prompt: &'a str,
    ) -> BoxFuture<'a, Result<String, RefineOutcome>> {
        Box::pin(async move {
            // Keep the shared box intact until the child using it exits.
            let _box_user = match harness {
                Harness::Claude => None,
                Harness::Codex => Some(self.codex.lock().await),
                Harness::Agy => Some(self.agy.lock().await),
            };
            if core.readonly_reason().is_some() {
                return Err(RefineOutcome::SpawnError);
            }
            run_headless(core, harness, cwd, prompt).await
        })
    }
}

pub(crate) fn candidates(
    settings: &SettingsValues,
    trigger: Harness,
    usage: &dyn UsageView,
    now: SystemTime,
) -> Vec<Harness> {
    let mut order = match settings.refine_policy {
        RefinePolicy::Off => vec![],
        RefinePolicy::Active => vec![trigger],
        RefinePolicy::Fixed => vec![settings.refine_fixed_cli],
        RefinePolicy::Priority if settings.refine_priority_order.is_empty() => {
            vec![Harness::Agy, Harness::Codex, Harness::Claude]
        }
        RefinePolicy::Priority => settings.refine_priority_order.clone(),
    };
    order.retain(|&harness| !usage.is_exhausted(harness, now));
    order
}

pub(crate) struct Dispatch<'a> {
    pub core: &'a Core,
    pub workspace: &'a str,
    pub cwd: &'a Path,
    pub prompt: &'a str,
    pub settings: &'a SettingsValues,
    pub trigger: Harness,
}

pub(crate) async fn dispatch(
    runner: &dyn Runner,
    req: Dispatch<'_>,
) -> (ContextRefineResult, Option<Body>) {
    if req.settings.refine_policy == RefinePolicy::Off {
        return (result(RefineOutcome::Off, None), None);
    }
    let order = candidates(
        req.settings,
        req.trigger,
        &*req.core.usage_view(),
        SystemTime::now(),
    );
    if order.is_empty() {
        notify(
            req.core,
            req.workspace,
            NoticeKind::RefineNoCandidate,
            None,
            "사용량 한도로 지금 요약할 수 있는 하니스가 없습니다.".into(),
        );
        return (result(RefineOutcome::NoCandidate, None), None);
    }

    let mut previous = None;
    for harness in order {
        if let Some((failed, outcome)) = previous {
            let tokens = if harness == Harness::Agy {
                ""
            } else {
                " 사용자 토큰을 소모할 수 있습니다."
            };
            notify(
                req.core,
                req.workspace,
                NoticeKind::RefineFallback,
                Some(harness),
                format!(
                    "{failed} 요약 {}. {harness}로 다시 시도합니다.{tokens}",
                    reason(outcome)
                ),
            );
        }
        let output = runner.run(req.core, harness, req.cwd, req.prompt).await;
        let body = output.and_then(|text| {
            if text.trim().is_empty() {
                return Err(RefineOutcome::Empty);
            }
            ir::parse_output(&text).ok_or(RefineOutcome::InvalidIr)
        });
        match body {
            Ok(body) => return (result(RefineOutcome::Success, Some(harness)), Some(body)),
            Err(outcome) => previous = Some((harness, outcome)),
        }
    }
    let (harness, outcome) = previous.expect("at least one attempted harness");
    notify(
        req.core,
        req.workspace,
        NoticeKind::RefineFailed,
        Some(harness),
        format!("{harness} 요약 {}.", reason(outcome)),
    );
    (result(outcome, Some(harness)), None)
}

pub(crate) fn result(outcome: RefineOutcome, harness: Option<Harness>) -> ContextRefineResult {
    ContextRefineResult { outcome, harness }
}

fn reason(outcome: RefineOutcome) -> &'static str {
    match outcome {
        RefineOutcome::Quota => "사용량 한도 소진",
        RefineOutcome::Empty => "응답 없음",
        RefineOutcome::InvalidIr => "응답 형식 오류",
        RefineOutcome::Unavailable => "하니스 사용 불가",
        _ => "실행 실패",
    }
}

pub(crate) fn notify(
    core: &Core,
    workspace: &str,
    kind: NoticeKind,
    harness: Option<Harness>,
    message: String,
) {
    core.notify(
        NoticeTarget::WorkspaceHosts(workspace.into()),
        NewNotice {
            kind,
            harness,
            message,
            actions: vec![],
        },
    );
}

async fn run_headless(
    core: &Core,
    harness: Harness,
    cwd: &Path,
    prompt: &str,
) -> Result<String, RefineOutcome> {
    let mut command = crate::env_probe::command(harness)
        .await
        .map_err(|_| RefineOutcome::Unavailable)?;
    let exe = PathBuf::from(command.as_std().get_program());
    if let Some((key, dir)) =
        home::prepare(core.home(), core.paths(), harness, &exe).map_err(|err| {
            tracing::warn!(%harness, %err, "정제 HOME 준비 실패");
            RefineOutcome::SpawnError
        })?
    {
        command.env(key, dir);
    }
    command
        .env_remove("CODEX_THREAD_ID")
        .env_remove("ANTIGRAVITY_CONVERSATION_ID");
    match harness {
        Harness::Claude => {
            command.current_dir(cwd).args([
                "-p",
                prompt,
                "--output-format",
                "stream-json",
                "--verbose",
                "--permission-mode",
                "acceptEdits",
                "--model",
                "claude-haiku-4-5",
            ]);
        }
        Harness::Codex => {
            command.current_dir(cwd).args([
                "-c",
                r#"model="gpt-5.4-mini""#,
                "exec",
                "--json",
                "--skip-git-repo-check",
                "-s",
                "read-only",
                "-",
            ]);
        }
        Harness::Agy => {
            command.current_dir(std::env::temp_dir()).args([
                "-p",
                prompt,
                "--dangerously-skip-permissions",
            ]);
        }
    }

    let input = (harness == Harness::Codex).then_some(prompt);
    let mut child = command
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|_| RefineOutcome::SpawnError)?;
    let stdout = child.stdout.take().expect("piped stdout");
    let stderr = child.stderr.take().expect("piped stderr");
    let stdin = child.stdin.take();
    let total = AtomicUsize::new(0);
    let send = async move {
        if let Some((mut stdin, payload)) = stdin.zip(input)
            && let Err(err) = stdin.write_all(payload.as_bytes()).await
            && err.kind() != std::io::ErrorKind::BrokenPipe
        {
            return Err(RefineOutcome::SpawnError);
        }
        Ok(())
    };
    let captured = tokio::time::timeout(LIMIT, async {
        let wait = async { child.wait().await.map_err(|_| RefineOutcome::SpawnError) };
        tokio::try_join!(
            wait,
            read_pipe(stdout, &total),
            read_pipe(stderr, &total),
            send
        )
    })
    .await;
    let (status, stdout, stderr, ()) = match captured {
        Ok(Ok(output)) => output,
        _ => {
            stop(&mut child).await;
            return Err(RefineOutcome::SpawnError);
        }
    };
    let stdout = String::from_utf8_lossy(&stdout);
    let stderr = String::from_utf8_lossy(&stderr);
    let text = assistant_text(harness, &stdout);
    if quota_error(&stderr) || (status.code().is_some_and(|n| n != 0) && quota_error(&text)) {
        return Err(RefineOutcome::Quota);
    }
    if !status.success() {
        return Err(RefineOutcome::SpawnError);
    }
    Ok(text)
}

async fn read_pipe(
    mut pipe: impl AsyncRead + Unpin,
    total: &AtomicUsize,
) -> Result<Vec<u8>, RefineOutcome> {
    let mut buffer = [0; 8192];
    let mut output = Vec::new();
    loop {
        let n = pipe
            .read(&mut buffer)
            .await
            .map_err(|_| RefineOutcome::SpawnError)?;
        if n == 0 {
            return Ok(output);
        }
        if total.fetch_add(n, Ordering::Relaxed) + n > MAX_OUTPUT {
            return Err(RefineOutcome::SpawnError);
        }
        output.extend_from_slice(&buffer[..n]);
    }
}

async fn stop(child: &mut Child) {
    if let Some(pid) = child.id() {
        // SAFETY: this is the still-owned PID of the child.
        unsafe { libc::kill(pid as libc::pid_t, libc::SIGTERM) };
        if !matches!(
            tokio::time::timeout(Duration::from_secs(1), child.wait()).await,
            Ok(Ok(_))
        ) {
            let _ = child.kill().await;
        }
    }
}

fn assistant_text(harness: Harness, stdout: &str) -> String {
    if harness == Harness::Agy {
        return stdout.into();
    }
    let mut text = String::new();
    for line in stdout.lines() {
        let Ok(event) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        match (harness, event["type"].as_str()) {
            (Harness::Claude, Some("assistant")) => {
                for block in event["message"]["content"].as_array().into_iter().flatten() {
                    if block["type"] == "text"
                        && let Some(part) = block["text"].as_str()
                    {
                        text.push_str(part);
                    }
                }
            }
            (Harness::Codex, Some("item.completed")) => {
                if let Some(part) = event["item"]["text"].as_str() {
                    text.push_str(part);
                }
            }
            _ => {}
        }
    }
    text
}

fn quota_error(text: &str) -> bool {
    static QUOTA: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(concat!(
            r"(?i)quota\s*(?:exceeded|exhausted|limit|reached|hit|error)|",
            r"exceed(?:ed|ing)?\s+(?:your\s+)?quota|out\s+of\s+quota|",
            r"rate[\s_-]*limit|resource[\s_-]*exhausted|",
            r"status[:\s]+429\b|\b429\s+(?:too\s+many|error|status|response|resource|client)|",
            r"too\s+many\s+requests",
        ))
        .expect("known quota pattern")
    });
    QUOTA.is_match(text)
}

#[cfg(test)]
mod tests;
