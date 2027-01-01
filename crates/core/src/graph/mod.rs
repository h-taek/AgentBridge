//! 코드 그래프: 워크스페이스의 파일·함수와 그 관계(spec/02 4.16절, spec/03 3.11절).

mod builtins;
mod cli;
pub mod index;
pub mod jobs;
pub mod lang;
pub mod link;
pub mod query;

use std::path::Path;

use crate::core::Core;
use crate::error::CoreError;
use crate::protocol::{
    Empty, GraphCall, GraphDirection, GraphFileNode, GraphFileResult, GraphFunction, GraphHit,
    GraphLink, GraphOverviewResult, GraphState, methods,
};
use crate::registry::Registry;
use jobs::Target;

/// 워크스페이스 폴더의 색인. 폴더가 없거나 '폴더 없음' 워크스페이스면 `None`이다.
pub(crate) fn workspace_target(core: &Core, ws: &str) -> Option<Target> {
    let root = crate::monitor::watch::workspace_folder(core, ws)?;
    let real = |p: &Path| ergane_platform::path::real(p).unwrap_or_else(|_| p.to_owned());
    if real(&root) == real(&core.paths().scratchpad_dir()) {
        return None;
    }
    Some(Target {
        ws: ws.to_owned(),
        root,
        db: core.paths().code_graph_db(ws, None),
        from: None,
    })
}

/// `/`로 이은 상대 경로. 색인은 git이 주는 모양으로 적는다.
fn slashed(relative: &Path) -> Option<String> {
    let parts: Option<Vec<&str>> = relative.iter().map(|part| part.to_str()).collect();
    Some(parts?.join("/"))
}

fn target_of(core: &Core, ws: &str) -> Result<Target, CoreError> {
    crate::monitor::require_workspace(core, ws)?;
    workspace_target(core, ws).ok_or_else(|| {
        CoreError::not_found("색인할 워크스페이스 폴더가 없다").with_text("fs.no-folder", [])
    })
}

/// 색인을 읽는 일은 화면과 다른 명령을 막지 않게 따로 돌린다.
async fn read<T: Send + 'static>(
    target: Target,
    f: impl FnOnce(&rusqlite::Connection) -> rusqlite::Result<T> + Send + 'static,
) -> Result<T, CoreError> {
    tokio::task::spawn_blocking(move || query::open(&target.db).and_then(|c| f(&c)))
        .await
        .map_err(|e| CoreError::failed(e.to_string()))?
        .map_err(|e| CoreError::failed(format!("코드 색인을 읽지 못했다: {e}")))
}

async fn overview(core: &Core, ws: &str) -> Result<GraphOverviewResult, CoreError> {
    let target = target_of(core, ws)?;
    let empty = |state, (done, total)| GraphOverviewResult {
        state,
        done,
        total,
        files: vec![],
        links: vec![],
    };
    if !core.settings().code_graph_enabled {
        return Ok(empty(GraphState::Off, (0, 0)));
    }
    if !query::is_ready(&target.db) {
        let count = core.graph().count(&target.db);
        return Ok(empty(GraphState::Indexing, count));
    }
    let (files, links) = read(target, query::overview).await?;
    Ok(GraphOverviewResult {
        state: GraphState::Ready,
        done: files.len(),
        total: files.len(),
        files: files
            .into_iter()
            .map(|(path, symbols)| GraphFileNode { path, symbols })
            .collect(),
        links,
    })
}

async fn file(core: &Core, ws: &str, path: String) -> Result<GraphFileResult, CoreError> {
    let p = path.clone();
    let local = read(target_of(core, ws)?, move |c| query::local(c, &p)).await?;
    let local =
        local.ok_or_else(|| CoreError::not_found(format!("색인에 없는 파일이다: {path}")))?;
    Ok(GraphFileResult {
        functions: (local.functions.into_iter())
            .map(|(name, line)| GraphFunction { name, line })
            .collect(),
        calls: (local.calls.into_iter())
            .map(|(from, to, certain)| GraphCall { from, to, certain })
            .collect(),
        links: (local.links.into_iter())
            .map(|l| GraphLink {
                path: l.path,
                function: l.function,
                name: l.name,
                direction: match l.incoming {
                    true => GraphDirection::In,
                    false => GraphDirection::Out,
                },
                certain: l.certain,
            })
            .collect(),
    })
}

async fn search(core: &Core, ws: &str, text: String) -> Result<Vec<GraphHit>, CoreError> {
    let text = text.trim().to_owned();
    if text.is_empty() {
        return Ok(vec![]);
    }
    let hits = read(target_of(core, ws)?, move |c| query::search(c, &text)).await?;
    let hit = |h: query::Hit| {
        let (line, function) = h.symbol.map(|(line, _, name)| (line as u32, name)).unzip();
        GraphHit {
            path: h.path,
            function,
            line,
        }
    };
    Ok(hits.into_iter().map(hit).collect())
}

pub fn register(r: &mut Registry) {
    r.cli_read("graph", cli::command);
    r.handle::<methods::GraphOpen, _, _>(|ctx, p| async move {
        let Some(host) = ctx.conn.host_id.clone() else {
            return Err(CoreError::invalid("화면 연결만 코드 그래프를 연다"));
        };
        let target = target_of(&ctx.core, &p.workspace_id)?;
        ctx.core.graph().open(&ctx.core, host, target);
        Ok(Empty {})
    });
    r.handle::<methods::GraphClose, _, _>(|ctx, p| async move {
        if let Some(host) = &ctx.conn.host_id {
            ctx.core.graph().close_view(host, &p.workspace_id);
        }
        Ok(Empty {})
    });
    r.handle::<methods::GraphOverview, _, _>(|ctx, p| async move {
        overview(&ctx.core, &p.workspace_id).await
    });
    r.handle::<methods::GraphFile, _, _>(|ctx, p| async move {
        file(&ctx.core, &p.workspace_id, p.path).await
    });
    r.handle::<methods::GraphSearch, _, _>(|ctx, p| async move {
        search(&ctx.core, &p.workspace_id, p.text).await
    });
    r.on_host_workspaces(|core, host, all| async move {
        core.graph().host_workspaces(&core, host, all);
    });
    r.on_host_detached(|core, host| async move { core.graph().detach(&host) });
    r.on_shutdown(|core, _reason| async move { core.graph().close().await });
}
