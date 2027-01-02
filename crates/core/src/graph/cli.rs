//! `graph …` 명령(spec/02 4.16절).

use std::time::Duration;

use super::jobs::{Stop, Target};
use super::query::{self, Refusal};
use crate::cli::args::{check_args, int_option, reject};
use crate::core::Core;
use crate::protocol::CliRunResult;
use crate::registry::CliCtx;

/// 갱신을 기다리는 시간. CLI의 기다림 한도(10초) 안에서 답할 틈을 남긴다.
const WAIT: Duration = Duration::from_secs(8);
/// `impact`가 따라가는 단계.
const DEPTH: usize = 3;

/// 동작, 사용법, 위치 인자의 최소·최대 수, 받는 옵션.
type Action = (
    &'static str,
    &'static str,
    usize,
    usize,
    &'static [&'static str],
);

const ACTIONS: &[Action] = &[
    ("query", "graph query <낱말>", 1, 1, &["--limit"]),
    ("node", "graph node <대상>", 1, 1, &["--limit"]),
    ("callers", "graph callers <대상>", 1, 1, &["--limit"]),
    ("callees", "graph callees <대상>", 1, 1, &["--limit"]),
    (
        "impact",
        "graph impact <대상> [--depth N]",
        1,
        1,
        &["--limit", "--depth"],
    ),
    (
        "explore",
        "graph explore <대상> <대상> …",
        2,
        usize::MAX,
        &["--limit"],
    ),
    ("files", "graph files [<폴더>]", 0, 1, &["--limit"]),
    (
        "affected",
        "graph affected <파일> …",
        1,
        usize::MAX,
        &["--limit"],
    ),
];

fn usage() -> CliRunResult {
    let mut out = String::from("사용법: ergane graph <동작>\n\n");
    for (_, usage, ..) in ACTIONS {
        out += &format!("  {usage}\n");
    }
    out += "\n<대상>은 파일 경로, 심볼 이름, <파일 경로>:<심볼 이름> 중 하나다. --limit N으로 줄 수를 바꾼다(기본 100).\n";
    CliRunResult::err(out, 2)
}

/// 이 세션이 묻는 색인. 격리 서브는 자기 worktree를, 그 밖은 워크스페이스 폴더를 본다.
fn target(core: &Core, ws: &str, session: Option<&str>) -> Option<Target> {
    let mut t = super::workspace_target(core, ws)?;
    let meta =
        session.and_then(|sid| crate::workspace_store::get_session(core.paths(), ws, sid).ok());
    if let Some(name) = meta.and_then(|m| m.agent_name) {
        let tree = core.paths().tree_dir(ws, &name);
        if tree.is_dir() {
            t.root = tree;
            t.from = Some(t.db);
            t.db = core.paths().code_graph_db(ws, Some(&name));
        }
    }
    Some(t)
}

pub(super) async fn command(ctx: CliCtx, args: Vec<String>) -> CliRunResult {
    let action = args
        .first()
        .and_then(|a| ACTIONS.iter().find(|(name, ..)| name == a));
    let Some((name, how, min, max, options)) = action else {
        return usage();
    };
    let args = &args[1..];
    let numbers = check_args(args, *max, options).and_then(|()| {
        let limit = int_option(args, "--limit")?;
        Ok((limit, int_option(args, "--depth")?))
    });
    let (limit, depth) = match numbers {
        Ok(n) => n,
        Err(m) => return reject(m),
    };
    let or =
        |n: Option<u64>, default| n.map_or(default, |n| usize::try_from(n).unwrap_or(usize::MAX));
    let (limit, depth) = (or(limit, query::LIMIT), or(depth, DEPTH));

    let core = &ctx.core;
    let Some(t) = target(
        core,
        &ctx.session.workspace_id,
        ctx.session.session_id.as_deref(),
    ) else {
        return reject("색인할 워크스페이스 폴더가 없다");
    };
    // 옵션은 모두 값을 하나씩 받는다(`check_args`). 폴더 아래의 절대 경로는 폴더 기준으로 바꾼다.
    let root = format!("{}/", ergane_platform::path::stored(&t.root));
    let mut words = Vec::new();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        if a.starts_with("--") {
            it.next();
        } else {
            let path = std::path::Path::new(a);
            let whole = path
                .is_absolute()
                .then(|| ergane_platform::path::stored(path));
            let a = whole.as_ref().unwrap_or(a);
            words.push(a.strip_prefix(&root).unwrap_or(a).to_owned());
        }
    }
    if words.len() < *min || words.iter().any(String::is_empty) {
        return reject(format!("사용법: {how}"));
    }

    let done = core.graph().request(core, t.clone(), true);
    let waited = tokio::select! {
        r = tokio::time::timeout(WAIT, done) => r,
        () = core.closing() => return reject("코드 그래프가 꺼져 있다."),
    };
    match waited {
        Ok(Ok(Ok(()))) => {}
        Ok(Ok(Err(Stop::Failed(why)))) => return reject(format!("코드를 색인하지 못했다: {why}")),
        // 껐거나, core가 내려간다.
        Ok(_) => return reject("코드 그래프가 꺼져 있다."),
        Err(_) => {
            let (done, total) = core.graph().count(&t.db);
            let text = format!("코드 색인 중이다 ({done} / {total}). 끝난 뒤 다시 부른다.\n");
            return CliRunResult::err(text, 1);
        }
    }
    let name = *name;
    let answer = tokio::task::spawn_blocking(move || {
        let c = query::open(&t.db)?;
        match name {
            "query" => query::query(&c, &words[0]),
            "node" => query::node(&c, &words[0]),
            "callers" => query::calls(&c, &words[0], true),
            "callees" => query::calls(&c, &words[0], false),
            "impact" => query::impact(&c, &words[0], depth),
            "explore" => query::explore(&c, &words),
            "files" => query::files(&c, words.first().map(String::as_str)),
            _ => query::affected(&c, &words),
        }
    })
    .await;
    match answer {
        Ok(Ok(lines)) => CliRunResult::ok(query::cut(lines, limit).join("\n") + "\n"),
        Ok(Err(Refusal::Reject(why))) => reject(why),
        Ok(Err(Refusal::Db(e))) => reject(format!("코드 색인을 읽지 못했다: {e}")),
        Err(e) => reject(format!("코드 색인을 읽지 못했다: {e}")),
    }
}
