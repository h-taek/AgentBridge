//! 요약 후보 정책, 격리 HOME과 헤드리스 정제 실행.

mod home;
mod served;

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::LazyLock;
use std::time::{Duration, SystemTime};

use regex::Regex;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, Command};
use tokio::sync::Mutex;

use crate::contracts::UsageView;
use crate::core::{Core, NewNotice, NoticeTarget};
use crate::error::CoreError;
use crate::harness::Harness;
use crate::ir::{self, Body};
use crate::models::{self, ListedModel, ModelScores};
use crate::protocol::{ContextRefineResult, NoticeKind, RefineOutcome, Text};
use crate::registry::{BoxFuture, Registry};
use crate::settings::{RefinePolicy, SettingsValues};
use crate::types::ModelTier;

pub(crate) use served::{SourceChat, opencode_running, sweep_hermes, sweep_opencode, wait_closed};

pub fn register(r: &mut Registry) {
    r.on_startup(|core: Core| async move {
        home::sweep_login_copy(core.home(), core.paths());
        Ok(())
    });
}

const LIMIT: Duration = Duration::from_secs(60);
/// Collected assistant text (and claude·agy error results).
const MAX_TEXT: usize = 1024 * 1024;
/// One stdout line; claude's `system` init line can be several hundred KiB.
const MAX_LINE: usize = 64 * 1024 * 1024;
const STDERR_TAIL: usize = 64 * 1024;
const LOG_TAIL_CHARS: usize = 500;
const CLOSING_POLL: Duration = Duration::from_millis(100);

pub(crate) trait Runner: Send + Sync {
    fn run<'a>(
        &'a self,
        core: &'a Core,
        harness: Harness,
        cwd: &'a Path,
        prompt: &'a str,
        source: Option<&'a SourceChat>,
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
        source: Option<&'a SourceChat>,
    ) -> BoxFuture<'a, Result<String, RefineOutcome>> {
        Box::pin(async move {
            // Keep the shared box intact until the child using it exits.
            let _box_user = match harness {
                Harness::Claude | Harness::Opencode | Harness::Hermes => None,
                Harness::Codex => Some(self.codex.lock().await),
                Harness::Agy => Some(self.agy.lock().await),
            };
            if core.readonly_reason().is_some() || core.is_closing() {
                return Err(RefineOutcome::SpawnError);
            }
            let model = model_of(core, harness).await;
            let model = model.as_deref();
            if harness.uses_server() {
                let source = source.filter(|chat| chat.server.harness == harness);
                return served::run(core, harness, cwd, prompt, source, model).await;
            }
            let command = match crate::env_probe::command(harness).await {
                Ok(command) => command,
                Err(err) => {
                    tracing::warn!(%harness, %err, "정제 실행 파일을 찾지 못했다");
                    return Err(RefineOutcome::Unavailable);
                }
            };
            let renew = Box::pin(crate::env_probe::command(Harness::Codex));
            run_headless(core, harness, command, renew, cwd, prompt, model).await
        })
    }
}

/// 설정 `refine.model`의 등급을 이 하니스에 준 모델. `None`이면 하니스 기본 모델로 돌린다(spec/02 3.2절).
async fn model_of(core: &Core, harness: Harness) -> Option<String> {
    let tier = core.settings().refine_model.tier()?;
    let scores = models::read_scores(&core.paths().model_scores_json())
        .await
        .inspect_err(|err| tracing::warn!(%err, "모델표를 읽지 못해 기본 모델로 정제한다"))
        .ok()?;
    if !scores.has_tier(harness, tier) {
        return None;
    }
    let listed = models::lookup(harness, core)
        .await
        .inspect_err(
            |err| tracing::warn!(%harness, %err, "모델 목록을 받지 못해 기본 모델로 정제한다"),
        )
        .ok()?;
    pick(listed, &scores, harness, tier)
}

/// 등급만 남고 지원이 끝난 모델은 하니스의 목록에 없어 고르지 않는다.
fn pick(
    listed: Vec<ListedModel>,
    scores: &ModelScores,
    harness: Harness,
    tier: ModelTier,
) -> Option<String> {
    listed
        .into_iter()
        .map(|row| row.id)
        .find(|id| scores.tier(harness, id) == Some(tier))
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
            SettingsValues::default().refine_priority_order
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
    /// 요약을 일으킨 세션이 opencode나 hermes면 그 대화(그 대화의 모델로 요약한다, spec/02 3.4절).
    pub source: Option<&'a SourceChat>,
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
            Text::new("refine.no-candidate", []),
        );
        return (result(RefineOutcome::NoCandidate, None), None);
    }

    let mut previous: Option<(Harness, RefineOutcome)> = None;
    for harness in order {
        if let Some((failed, outcome)) = previous {
            let (code, tokens) = if harness == Harness::Agy {
                ("refine.fallback", "")
            } else {
                (
                    "refine.fallback-usage",
                    " 사용자 토큰을 소모할 수 있습니다.",
                )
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
                Text::new(
                    code,
                    [
                        ("failed", failed.to_string()),
                        ("harness", harness.to_string()),
                        ("reason", reason_code(outcome).to_owned()),
                    ],
                ),
            );
        }
        let output = runner
            .run(req.core, harness, req.cwd, req.prompt, req.source)
            .await;
        let body = output
            .and_then(|text| {
                if text.trim().is_empty() {
                    return Err(RefineOutcome::Empty);
                }
                ir::parse_output(&text).ok_or(RefineOutcome::InvalidIr)
            })
            .inspect_err(|&outcome| {
                // Run failures are logged by the runner; these two only show up here.
                if matches!(outcome, RefineOutcome::Empty | RefineOutcome::InvalidIr) {
                    tracing::warn!(%harness, reason = reason(outcome), "정제 응답을 쓸 수 없다");
                }
            });
        match body {
            Ok(body) => return (result(RefineOutcome::Success, Some(harness)), Some(body)),
            // A run stopped by shutdown is not a harness failure: no fallback, no notice.
            Err(outcome) if req.core.is_closing() => {
                return (result(outcome, Some(harness)), None);
            }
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
        Text::new(
            "refine.failed",
            [
                ("harness", harness.to_string()),
                ("reason", reason_code(outcome).to_owned()),
            ],
        ),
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

fn reason_code(outcome: RefineOutcome) -> &'static str {
    match outcome {
        RefineOutcome::Quota => "@refine.reason.quota",
        RefineOutcome::Empty => "@refine.reason.empty",
        RefineOutcome::InvalidIr => "@refine.reason.invalid",
        RefineOutcome::Unavailable => "@refine.reason.unavailable",
        _ => "@refine.reason.failed",
    }
}

pub(crate) fn notify(
    core: &Core,
    workspace: &str,
    kind: NoticeKind,
    harness: Option<Harness>,
    message: String,
    text: Text,
) {
    core.notify(
        NoticeTarget::WorkspaceHosts(workspace.into()),
        NewNotice {
            kind,
            harness,
            message,
            text,
            actions: vec![],
        },
    );
}

/// 요약할 때 하니스의 코딩용 시스템 프롬프트를 대신한다. 할 일과 출력 형식은 요약 프롬프트에 있다.
pub(crate) const SYSTEM_PROMPT: &str = "You compress coding agent conversation logs. Follow the instructions in the message and output only what it asks for.";

/// 요약 지시는 명령줄에 싣지 않고 하니스가 표준 입력으로 받는 모양으로 준다(spec/03 8.4절).
fn stdin_payload(harness: Harness, prompt: &str) -> String {
    match harness {
        Harness::Agy => {
            let content = json!([{"type": "text", "text": prompt}]);
            let message = json!({"role": "user", "content": content});
            format!("{}\n", json!({"event": "user", "message": message}))
        }
        _ => prompt.to_owned(),
    }
}

fn args(harness: Harness, model: Option<&str>) -> Vec<String> {
    let mut args: Vec<String> = vec![];
    if let Some(model) = model {
        match harness {
            Harness::Codex => args.extend(["-c".into(), format!("model={}", Value::from(model))]),
            _ => args.extend(["--model".into(), model.into()]),
        }
    }
    let rest: &[&str] = match harness {
        Harness::Claude => &[
            "-p",
            "--output-format",
            "stream-json",
            "--verbose",
            // claude는 격리 HOME이 없다. 요약 대화가 사용자의 `~/.claude/projects`에 쌓이지 않게 하고,
            // 사용자의 CLAUDE.md·훅·스킬·MCP가 요약에 섞이지 않게 한다.
            "--no-session-persistence",
            "--safe-mode",
            "--system-prompt",
            SYSTEM_PROMPT,
            "--tools",
            "",
            // 생각을 켜 두면 답을 쓰기 전에 시한 60초를 다 쓴다.
            "--settings",
            r#"{"alwaysThinkingEnabled":false}"#,
        ],
        Harness::Codex => &[
            "exec",
            "--json",
            "--ephemeral",
            "--skip-git-repo-check",
            "-s",
            "read-only",
            "-",
        ],
        Harness::Agy => &[
            "--input-format",
            "stream-json",
            "--output-format",
            "stream-json",
            "--dangerously-skip-permissions",
        ],
        Harness::Opencode | Harness::Hermes => unreachable!("요약을 서버 API로 한다"),
    };
    args.extend(rest.iter().map(|arg| (*arg).to_owned()));
    args
}

async fn run_headless(
    core: &Core,
    harness: Harness,
    mut command: Command,
    renew: BoxFuture<'_, Result<Command, CoreError>>,
    cwd: &Path,
    prompt: &str,
    model: Option<&str>,
) -> Result<String, RefineOutcome> {
    let exe = PathBuf::from(command.as_std().get_program());
    // 박스 준비는 동기 파일 작업(재생성 때 삭제 재시도로 잠들기도 한다)이라 Tokio 워커 밖에서 한다.
    let (home_env, paths, exe_path) = (core.home().clone(), core.paths().clone(), exe.clone());
    let prepared =
        tokio::task::spawn_blocking(move || home::prepare(&home_env, &paths, harness, &exe_path))
            .await
            .map_err(|err| {
                tracing::warn!(%harness, %err, "정제 HOME 준비 작업이 끝나지 않았다");
                RefineOutcome::SpawnError
            })?
            .map_err(|err| {
                tracing::warn!(%harness, %err, "정제 HOME 준비 실패");
                RefineOutcome::SpawnError
            })?;
    // `_login`은 이 함수가 어떻게 끝나든(버려져도) 떨어지며 사본을 지운다.
    let _login = match &prepared {
        Some((_, dir)) if harness == Harness::Codex => {
            // 사용량 조회의 갱신과 같은 줄에서 갱신하고, 갱신이 파일을 바꾸는 도중에 읽지 않게 사본까지 만든다.
            let usage = core.usage_view();
            // 줄을 기다리는 동안 내려가기가 시작됐으면 갱신을 새로 띄우지 않는다.
            let expiring = || !core.is_closing() && home::login_expiring(core.home());
            let codex_home = core.home().codex_dir();
            let _lane = usage
                .codex_login(core.version(), &codex_home, &expiring, renew)
                .await;
            // 사본의 수를 먼저 올리고 닫힘을 본다. 거꾸로면 그 사이에 종료 대기가 사본이 없다고 보고 지나갈 수 있다.
            let login = home::LoginCopy::reserve(core.home(), dir);
            if core.is_closing() {
                return Err(RefineOutcome::SpawnError);
            }
            login.write().map_err(|err| {
                tracing::warn!(%err, "codex 로그인 사본을 만들지 못했다");
                RefineOutcome::SpawnError
            })?;
            Some(login)
        }
        _ => None,
    };
    if let Some((key, dir)) = prepared {
        command.env(key, dir);
    }
    command
        .args(args(harness, model))
        .current_dir(if harness == Harness::Agy {
            std::env::temp_dir()
        } else {
            cwd.to_owned()
        });
    let input = stdin_payload(harness, prompt);
    let mut child = match command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
    {
        Ok(child) => child,
        Err(err) => {
            tracing::warn!(%harness, %err, "정제 실행 실패: 띄우지 못했다");
            return Err(RefineOutcome::SpawnError);
        }
    };
    let captured = capture(&mut child, harness, Some(&input), LIMIT, &|| {
        core.is_closing()
    })
    .await;
    classify(harness, captured)
}

/// Why a headless run produced no usable output.
#[derive(Debug, PartialEq)]
enum Failure {
    Io,
    Timeout,
    OutputLimit,
    Closing,
}

#[derive(Debug, Default, PartialEq)]
struct Collected {
    /// Assistant text that the IR is parsed from.
    text: String,
    /// claude `result` events with `is_error: true`, agy `result.error` of a failed result.
    error: String,
    /// claude or agy reported a failed result, whatever its text (it can be empty or not a string).
    is_error: bool,
}

struct Captured {
    status: std::process::ExitStatus,
    collected: Collected,
    stderr: String,
}

/// Runs the child to the end, stopping it on timeout, output overflow or core shutdown.
async fn capture(
    child: &mut Child,
    harness: Harness,
    input: Option<&str>,
    limit: Duration,
    closing: &(dyn Fn() -> bool + Sync),
) -> Result<Captured, Failure> {
    let stdout = child.stdout.take().expect("piped stdout");
    let stderr = child.stderr.take().expect("piped stderr");
    let stdin = child.stdin.take();
    let send = async move {
        if let Some((mut stdin, payload)) = stdin.zip(input)
            && let Err(err) = stdin.write_all(payload.as_bytes()).await
            && err.kind() != std::io::ErrorKind::BrokenPipe
        {
            return Err(Failure::Io);
        }
        Ok(())
    };
    let watch_closing = async {
        loop {
            tokio::time::sleep(CLOSING_POLL).await;
            if closing() {
                return;
            }
        }
    };
    let outcome = {
        let wait = async { child.wait().await.map_err(|_| Failure::Io) };
        let work =
            async { tokio::try_join!(wait, collect(harness, stdout), stderr_tail(stderr), send) };
        tokio::select! {
            done = tokio::time::timeout(limit, work) => done.unwrap_or(Err(Failure::Timeout)),
            () = watch_closing => Err(Failure::Closing),
        }
    };
    match outcome {
        Ok((status, collected, stderr, ())) => Ok(Captured {
            status,
            collected,
            stderr,
        }),
        Err(failure) => {
            stop(child).await;
            Err(failure)
        }
    }
}

/// Reads stdout line by line and keeps only the text the IR needs, so large
/// events (claude's `system` init line lists every tool) do not count.
async fn collect(harness: Harness, stdout: impl AsyncRead + Unpin) -> Result<Collected, Failure> {
    let mut collected = Collected::default();
    let mut reader = BufReader::new(stdout);
    let mut line = Vec::new();
    loop {
        let buf = reader.fill_buf().await.map_err(|_| Failure::Io)?;
        if buf.is_empty() {
            collected.line(harness, &line)?;
            return Ok(collected);
        }
        let (take, end) = match buf.iter().position(|&b| b == b'\n') {
            Some(i) => (i, true),
            None => (buf.len(), false),
        };
        if line.len() + take > MAX_LINE {
            return Err(Failure::OutputLimit);
        }
        line.extend_from_slice(&buf[..take]);
        reader.consume(take + usize::from(end));
        if end {
            collected.line(harness, &line)?;
            line.clear();
        }
    }
}

impl Collected {
    fn line(&mut self, harness: Harness, raw: &[u8]) -> Result<(), Failure> {
        let line = String::from_utf8_lossy(raw);
        let line = line.trim();
        if line.is_empty() {
            return Ok(());
        }
        if let Ok(event) = serde_json::from_str::<Value>(line) {
            match (harness, event["type"].as_str()) {
                (Harness::Claude, Some("assistant")) => {
                    for block in event["message"]["content"].as_array().into_iter().flatten() {
                        if block["type"] == "text"
                            && let Some(part) = block["text"].as_str()
                        {
                            self.text.push_str(part);
                        }
                    }
                }
                (Harness::Claude, Some("result")) if event["is_error"] == true => {
                    self.is_error = true;
                    if let Some(part) = event["result"].as_str() {
                        self.error.push_str(part);
                    }
                }
                // agy는 이벤트 이름이 `event`에 있다. 실패한 결과의 `response`는 요약이 아니다.
                (Harness::Agy, _) if event["event"] == "result" => {
                    let result = &event["result"];
                    if result["status"] == "SUCCESS" {
                        self.text
                            .push_str(result["response"].as_str().unwrap_or_default());
                    } else {
                        self.is_error = true;
                        // 글이 아니면 JSON 글로 담아 한도 판정과 오류 글에 쓴다.
                        match &result["error"] {
                            Value::Null => {}
                            Value::String(text) => self.error.push_str(text),
                            other => self.error.push_str(&other.to_string()),
                        }
                    }
                }
                (Harness::Codex, Some("item.completed")) => {
                    if let Some(part) = event["item"]["text"].as_str() {
                        self.text.push_str(part);
                    }
                }
                _ => {}
            }
        }
        if self.text.len() + self.error.len() > MAX_TEXT {
            return Err(Failure::OutputLimit);
        }
        Ok(())
    }
}

/// Keeps the last `STDERR_TAIL` bytes: enough for quota detection and the log.
async fn stderr_tail(mut pipe: impl AsyncRead + Unpin) -> Result<String, Failure> {
    let mut buffer = vec![0; 8192];
    let mut tail = Vec::new();
    loop {
        let n = pipe.read(&mut buffer).await.map_err(|_| Failure::Io)?;
        if n == 0 {
            return Ok(String::from_utf8_lossy(&tail).into_owned());
        }
        tail.extend_from_slice(&buffer[..n]);
        if tail.len() > STDERR_TAIL {
            tail.drain(..tail.len() - STDERR_TAIL);
        }
    }
}

/// Maps a finished run to its outcome and logs why a run failed.
fn classify(
    harness: Harness,
    captured: Result<Captured, Failure>,
) -> Result<String, RefineOutcome> {
    let captured = match captured {
        Ok(captured) => captured,
        Err(Failure::Closing) => {
            tracing::info!(%harness, "core가 내려가 정제를 멈췄다");
            return Err(RefineOutcome::SpawnError);
        }
        Err(failure) => {
            let reason = match failure {
                Failure::Timeout => "시한 60초 초과",
                Failure::OutputLimit => "출력 상한 초과",
                _ => "입출력 오류",
            };
            tracing::warn!(%harness, reason, "정제 실행 실패");
            return Err(RefineOutcome::SpawnError);
        }
    };
    let Captured {
        status,
        collected,
        stderr,
    } = captured;
    let failed = !status.success();
    if quota_error(&stderr)
        || quota_error(&collected.error)
        || (failed && quota_error(&collected.text))
    {
        tracing::warn!(%harness, "정제 실패: 사용량 한도");
        return Err(RefineOutcome::Quota);
    }
    // claude can end with an error result and still exit 0; its earlier text is not a summary.
    if failed || collected.is_error {
        tracing::warn!(
            %harness,
            %status,
            error_result = collected.is_error,
            error = last_chars(&collected.error, LOG_TAIL_CHARS),
            stderr = last_chars(&stderr, LOG_TAIL_CHARS),
            "정제 실행 실패: 종료 코드 또는 오류 결과"
        );
        return Err(RefineOutcome::SpawnError);
    }
    Ok(collected.text)
}

fn last_chars(text: &str, count: usize) -> &str {
    let text = text.trim_end();
    let start = text
        .char_indices()
        .rev()
        .nth(count.saturating_sub(1))
        .map_or(0, |(i, _)| i);
    &text[start..]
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
