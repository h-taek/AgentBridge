//! 읽기 명령 `context`·`turns`(spec/02 4.3절). 출력은 사람이 읽는 텍스트이고 지금 TS(`agentCli/read.ts`, `irRender.ts`)와
//! 같다. 끝 개행은 명령 처리기가 붙인다.

use crate::cli::args::{fail, int_option, reject};
use crate::compaction;
use crate::core::Core;
use crate::error::CoreError;
use crate::protocol::{CliRunResult, IrSource};
use crate::registry::CliCtx;
use crate::turns;
use crate::types::{Ir, IrFileStatus, IrTestStatus, TurnRecord};
use crate::workspace_id::is_safe_segment;

pub const DEFAULT_TURNS: u64 = 3;

pub const NO_IR: &str = "저장된 작업 상태가 없다. 아직 압축된 맥락이 쌓이지 않았다.";
pub const NO_TURNS: &str = "기록된 턴이 없다.";

fn list(items: &[String], indent: &str) -> String {
    if items.is_empty() {
        return format!("{indent}(none)");
    }
    items
        .iter()
        .map(|s| format!("{indent}- {s}"))
        .collect::<Vec<_>>()
        .join("\n")
}

fn last<T>(v: &[T], n: usize) -> &[T] {
    &v[v.len().saturating_sub(n)..]
}

fn non_empty(s: &Option<String>) -> Option<&str> {
    s.as_deref().filter(|s| !s.is_empty())
}

fn intent(ir: &Ir) -> String {
    let goal = if ir.intent.goal.is_empty() {
        "(unset)"
    } else {
        &ir.intent.goal
    };
    let mut lines = vec![format!("goal: {goal}")];
    if let Some(role) = non_empty(&ir.intent.role) {
        lines.push(format!("role: {role}"));
    }
    if let Some(c) = ir.intent.constraints.as_ref().filter(|c| !c.is_empty()) {
        lines.push("constraints:".into());
        lines.push(list(c, "  "));
    }
    lines.join("\n")
}

fn decisions(ir: &Ir) -> String {
    if ir.decisions.is_empty() {
        return "(no decisions)".into();
    }
    last(&ir.decisions, 10)
        .iter()
        .map(|d| {
            let head = if d.topic.is_empty() {
                d.choice.clone()
            } else {
                format!("{} → {}", d.topic, d.choice)
            };
            let mut s = format!("- {head}");
            if let Some(r) = non_empty(&d.rationale) {
                s.push_str(&format!("\n  rationale: {r}"));
            }
            s
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn file_status(s: IrFileStatus) -> &'static str {
    match s {
        IrFileStatus::Modified => "modified",
        IrFileStatus::Created => "created",
        IrFileStatus::Deleted => "deleted",
        IrFileStatus::Read => "read",
    }
}

fn test_status(s: IrTestStatus) -> &'static str {
    match s {
        IrTestStatus::Passed => "passed",
        IrTestStatus::Failed => "failed",
        IrTestStatus::Pending => "pending",
        IrTestStatus::Skipped => "skipped",
    }
}

fn files(ir: &Ir) -> String {
    if ir.files.is_empty() {
        return "(no file changes)".into();
    }
    last(&ir.files, 15)
        .iter()
        .map(|f| {
            let summary = non_empty(&f.summary).map_or(String::new(), |s| format!(" — {s}"));
            format!("- [{}] {}{summary}", file_status(f.status), f.path)
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn commands(ir: &Ir) -> String {
    if ir.commands.is_empty() {
        return "(no commands run)".into();
    }
    last(&ir.commands, 10)
        .iter()
        .map(|c| {
            let ec = c
                .exit_code
                .map_or(String::new(), |e| format!(" (exit {e})"));
            let summary = non_empty(&c.summary).map_or(String::new(), |s| format!(" — {s}"));
            format!("- `{}`{ec}{summary}", c.cmd)
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn tests(ir: &Ir) -> String {
    if ir.tests.is_empty() {
        return "(no test results)".into();
    }
    last(&ir.tests, 5)
        .iter()
        .map(|t| {
            let fail = non_empty(&t.failure_summary).map_or(String::new(), |s| format!(" — {s}"));
            format!("- [{}] {}{fail}", test_status(t.status), t.name)
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn pending(ir: &Ir) -> String {
    if ir.pending.is_empty() {
        return "(no pending items)".into();
    }
    last(&ir.pending, 5)
        .iter()
        .map(|p| {
            let mut s = format!("- {}", p.task);
            if let Some(b) = p.blockers.as_ref().filter(|b| !b.is_empty()) {
                s.push_str(&format!("\n  blockers: {}", b.join(", ")));
            }
            if let Some(n) = non_empty(&p.next_step) {
                s.push_str(&format!("\n  next: {n}"));
            }
            s
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// IR의 여섯 절(`### Intent` … `### Pending`).
pub fn render_ir_sections(ir: &Ir) -> String {
    [
        "### Intent".to_owned(),
        intent(ir),
        String::new(),
        "### Decisions".into(),
        decisions(ir),
        String::new(),
        "### Files".into(),
        files(ir),
        String::new(),
        "### Commands".into(),
        commands(ir),
        String::new(),
        "### Tests".into(),
        tests(ir),
        String::new(),
        "### Pending".into(),
        pending(ir),
    ]
    .join("\n")
}

/// `context`의 본문. `pending`은 아직 요약에 들어가지 않은 턴 수.
pub fn render_context(ir: Option<&Ir>, pending_turns: usize) -> String {
    let Some(ir) = ir else {
        return NO_IR.into();
    };
    let at = &ir.meta.updated_at;
    let boundary = if pending_turns > 0 {
        format!(
            "{at}까지의 대화를 압축한 상태다. 그 뒤 {pending_turns}턴은 아직 여기 없다 — `turns --last {pending_turns}`로 원문을 본다."
        )
    } else {
        format!("{at}까지의 대화를 압축한 상태다. 그 뒤 쌓인 턴은 없다.")
    };
    format!(
        "## 작업 상태 (압축된 맥락)\n\n{boundary}\n\n{}",
        render_ir_sections(ir)
    )
}

/// `turns`의 본문. `all`은 오래된 것부터.
pub fn render_turns(all: &[TurnRecord], last_n: usize) -> String {
    if all.is_empty() {
        return NO_TURNS.into();
    }
    let turns = last(all, last_n);
    let mut lines = vec![
        format!("## 최근 대화 원문 ({}턴, 오래된 것부터)", turns.len()),
        String::new(),
    ];
    for t in turns {
        lines.push(format!("[{} · {}]", t.model, t.completed_at));
        lines.push(format!("user: {}", t.user));
        lines.push(format!("assistant: {}", t.assistant_body));
        if !t.tool_calls.is_empty() {
            lines.push("tools:".into());
            for c in &t.tool_calls {
                let tool = if c.tool.is_empty() { "?" } else { &c.tool };
                lines.push(format!("  - {tool}({})", c.arg));
            }
        }
        lines.push(String::new());
    }
    trim_end(&lines.join("\n"))
}

/// JS `trimEnd`.
fn trim_end(s: &str) -> String {
    s.trim_end_matches(crate::memory::format::is_js_space)
        .to_owned()
}

fn workspace_id_ok(ctx: &CliCtx) -> Result<&str, CoreError> {
    let id = ctx.session.workspace_id.as_str();
    if is_safe_segment(id) {
        Ok(id)
    } else {
        Err(CoreError::invalid("워크스페이스 ID가 잘못됐다"))
    }
}

/// `context`.
pub async fn context_text(core: &Core, ws: &str) -> Result<String, CoreError> {
    let got = compaction::get_context(core, ws).await?;
    let ir = match got.ir_source {
        IrSource::None => None,
        _ => got.ir.as_ref(),
    };
    Ok(render_context(ir, got.turns.len()))
}

/// `turns --last N`.
pub async fn turns_text(core: &Core, ws: &str, last_n: usize) -> Result<String, CoreError> {
    let turns_path = core.paths().turns_jsonl(ws);
    let archive = core.paths().archive_dir(ws);
    let all = core
        .queues()
        .workspace(ws)
        .run(|| async move { turns::read_history(&turns_path, &archive) })
        .await?
        .map_err(|e| CoreError::failed(format!("턴 기록을 읽지 못했다: {e}")))?;
    Ok(render_turns(&all, last_n))
}

pub(crate) async fn cmd_context(ctx: CliCtx, _args: Vec<String>) -> CliRunResult {
    let ws = match workspace_id_ok(&ctx) {
        Ok(w) => w.to_owned(),
        Err(e) => return fail(&e),
    };
    match context_text(&ctx.core, &ws).await {
        Ok(t) => CliRunResult::ok(format!("{t}\n")),
        Err(e) => fail(&e),
    }
}

pub(crate) async fn cmd_turns(ctx: CliCtx, args: Vec<String>) -> CliRunResult {
    let n = match int_option(&args, "--last") {
        Ok(n) => n.unwrap_or(DEFAULT_TURNS),
        Err(m) => return reject(m),
    };
    let ws = match workspace_id_ok(&ctx) {
        Ok(w) => w.to_owned(),
        Err(e) => return fail(&e),
    };
    match turns_text(&ctx.core, &ws, usize::try_from(n).unwrap_or(usize::MAX)).await {
        Ok(t) => CliRunResult::ok(format!("{t}\n")),
        Err(e) => fail(&e),
    }
}
