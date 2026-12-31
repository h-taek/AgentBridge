//! 기억 명령 `memory global|project|read|add|update|delete`(spec/02 4.3·4.4절). 읽기·쓰기는 `memory` 모듈 함수를 부른다.

use crate::cli::args::{check_args, fail, reject, str_option};
use crate::memory::format::{scope_str, type_str};
use crate::memory::{self, MemoryRecord, WriteCaller, WriteFields, WriteRequest};
use crate::protocol::CliRunResult;
use crate::registry::CliCtx;
use crate::types::MemoryScope;

fn scope_label(scope: MemoryScope) -> &'static str {
    crate::memory::store::scope_label(scope)
}

pub const NO_PROJECT_SIDE: &str = "이 워크스페이스의 프로젝트 기억 자리를 찾을 수 없다.";

fn render_list(docs: &[MemoryRecord], full: bool) -> String {
    let mut lines: Vec<String> = vec![];
    for d in docs {
        let f = &d.fields;
        lines.push(format!("- {} — {}", f.name, f.description));
        lines.push(format!(
            "  {}{}",
            type_str(f.memory_type),
            if f.pinned { " · pinned" } else { "" }
        ));
        if full && !f.body.is_empty() {
            lines.push(format!(
                "  {}",
                f.body.split('\n').collect::<Vec<_>>().join("\n  ")
            ));
        }
    }
    lines.join("\n")
}

/// `memory global|project [--full]`의 본문. 프로젝트 자리를 못 정했으면 `docs`가 `None`.
pub fn render_memory(scope: MemoryScope, docs: Option<&[MemoryRecord]>, full: bool) -> String {
    let label = scope_label(scope);
    let docs = match (scope, docs) {
        (MemoryScope::Project, None) => return NO_PROJECT_SIDE.into(),
        (_, None) => &[][..],
        (_, Some(d)) => d,
    };
    if docs.is_empty() {
        return format!("{label} 기억이 아직 없다.");
    }
    let head = if full {
        format!("## {label} 기억 ({}건, 전문)", docs.len())
    } else {
        format!(
            "## {label} 기억 ({}건, 요약)\n\n줄 앞의 값이 이름이다. 전문은 --full로 본다.",
            docs.len()
        )
    };
    format!("{head}\n\n{}", render_list(docs, full))
}

/// `memory read`의 본문. 못 찾았으면 `hit`이 `None`.
pub fn render_read(name: &str, hit: Option<&(MemoryScope, MemoryRecord)>) -> String {
    let Some((scope, rec)) = hit else {
        return format!("\"{name}\"에 해당하는 기억이 없다. 이름은 기억 목차 줄 앞에 있다.");
    };
    let f = &rec.fields;
    let text = [
        format!(
            "## {} ({} · {}{})",
            f.name,
            scope_str(*scope),
            type_str(f.memory_type),
            if f.pinned { " · pinned" } else { "" }
        ),
        f.description.clone(),
        String::new(),
        f.body.clone(),
    ]
    .join("\n");
    text.trim_end_matches(crate::memory::format::is_js_space)
        .to_owned()
}

async fn list_cmd(ctx: CliCtx, args: Vec<String>, scope: MemoryScope) -> CliRunResult {
    let full = args.iter().any(|a| a == "--full");
    let docs = memory::list_for_cli(&ctx.core, &ctx.session.workspace_dir, scope).await;
    CliRunResult::ok(format!("{}\n", render_memory(scope, docs.as_deref(), full)))
}

pub(crate) async fn cmd_global(ctx: CliCtx, args: Vec<String>) -> CliRunResult {
    list_cmd(ctx, args, MemoryScope::Global).await
}

pub(crate) async fn cmd_project(ctx: CliCtx, args: Vec<String>) -> CliRunResult {
    list_cmd(ctx, args, MemoryScope::Project).await
}

fn name_arg<'a>(args: &'a [String], cmd: &str) -> Result<&'a str, CliRunResult> {
    match args.first() {
        Some(n) if !n.is_empty() && !n.starts_with("--") => Ok(n),
        _ => Err(reject(format!("{cmd}에는 기억 이름이 온다"))),
    }
}

pub(crate) async fn cmd_read(ctx: CliCtx, args: Vec<String>) -> CliRunResult {
    let name = match name_arg(&args, "memory read") {
        Ok(n) => n.to_owned(),
        Err(r) => return r,
    };
    let hit = memory::read_for_cli(&ctx.core, &ctx.session.workspace_dir, &name).await;
    CliRunResult::ok(format!("{}\n", render_read(&name, hit.as_ref())))
}

fn fields(args: &[String]) -> Result<WriteFields, String> {
    Ok(WriteFields {
        name: str_option(args, "--name")?,
        description: str_option(args, "--description")?,
        memory_type: str_option(args, "--type")?,
        body: str_option(args, "--body")?,
    })
}

/// 쓰기를 한다. 거절은 디스크를 건드리기 전에 끝낸다: 서브 세션·인자 검사·세션 자리를 먼저 보고, 그다음에야 프로젝트 자리 확정
/// (origin 이전이 일어날 수 있다)과 쓰기로 간다. 이름 겹침·없는 이름처럼 자리를 정해야 알 수 있는 거절만 그 뒤다.
async fn write_cmd(ctx: CliCtx, req: WriteRequest) -> CliRunResult {
    let caller = WriteCaller {
        workspace_dir: ctx.session.workspace_dir.clone(),
        session_id: ctx.session.session_id.clone(),
    };
    if let Err(e) = precheck(&caller, &req) {
        return fail(&e);
    }
    match memory::write::write(&ctx.core, &caller, req).await {
        Ok(out) => CliRunResult::ok(format!("{out}\n")),
        Err(e) => fail(&e),
    }
}

/// 기억 줄과 프로젝트 자리 없이 정할 수 있는 거절. `write`와 같은 순서(서브 → 인자 → 세션 자리)와 문구다. 인자는 프로젝트 자리가
/// 있다고 보고 검사한다(`--scope project`인데 자리가 없는 경우만 `write`가 자리를 정한 뒤 거절한다).
fn precheck(caller: &WriteCaller, req: &WriteRequest) -> Result<(), crate::error::CoreError> {
    use crate::memory::Side;
    if memory::write::is_sub_session(&caller.workspace_dir, caller.session_id.as_deref()) {
        return Err(crate::error::CoreError::not_allowed(
            memory::write::SUB_REFUSAL,
        ));
    }
    memory::write::parse(req.clone(), &[Side::global(), Side::project("precheck")])?;
    if caller.session_id.as_deref().is_none_or(str::is_empty) {
        return Err(crate::error::CoreError::not_allowed(
            memory::write::NO_SESSION_REFUSAL,
        ));
    }
    Ok(())
}

const FIELD_OPTS: [&str; 4] = ["--name", "--description", "--type", "--body"];

pub(crate) async fn cmd_add(ctx: CliCtx, args: Vec<String>) -> CliRunResult {
    let opts = ["--scope", "--name", "--description", "--type", "--body"];
    if let Err(m) = check_args(&args, 0, &opts) {
        return reject(m);
    }
    let (scope, fields) = match (str_option(&args, "--scope"), fields(&args)) {
        (Ok(s), Ok(f)) => (s, f),
        (Err(m), _) | (_, Err(m)) => return reject(m),
    };
    write_cmd(ctx, WriteRequest::Add { scope, fields }).await
}

pub(crate) async fn cmd_update(ctx: CliCtx, args: Vec<String>) -> CliRunResult {
    let target = match name_arg(&args, "memory update") {
        Ok(n) => n.to_owned(),
        Err(r) => return r,
    };
    if let Err(m) = check_args(&args, 1, &FIELD_OPTS) {
        return reject(m);
    }
    let fields = match fields(&args[1..]) {
        Ok(f) => f,
        Err(m) => return reject(m),
    };
    write_cmd(
        ctx,
        WriteRequest::Update {
            target: Some(target),
            fields,
        },
    )
    .await
}

pub(crate) async fn cmd_delete(ctx: CliCtx, args: Vec<String>) -> CliRunResult {
    let target = match name_arg(&args, "memory delete") {
        Ok(n) => n.to_owned(),
        Err(r) => return r,
    };
    if let Err(m) = check_args(&args, 1, &[]) {
        return reject(m);
    }
    write_cmd(
        ctx,
        WriteRequest::Delete {
            target: Some(target),
        },
    )
    .await
}
