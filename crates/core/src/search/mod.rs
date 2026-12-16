//! 열린 워크스페이스의 세션 제목·대화 기록 찾기, `search.query`(spec/03 3.10절, spec/02 6.4절).
//!
//! 세션은 제목만, 대화는 AgentBridge가 저장한 기록 세 곳(`turns.jsonl`의 원문 턴, `ir.json`의 요약, `archive/`의 스냅샷)만
//! 본다. 하니스 원본은 읽지 않는다. 글자 일치는 대소문자를 가리지 않는 부분 문자열이고, 입력 전체를 한 덩어리로 본다.
//! 대상은 요청한 화면이 연 워크스페이스와 요청 id의 교집합이다(spec/02 6.4절 '열린 워크스페이스').
//! 결과는 `workspaceIds` 순서대로 모으고(워크스페이스 안은 원문 턴 새것부터 → 요약 → 스냅샷 새것부터), 종류마다 100건에서 멈춘다.

use std::path::Path;

use crate::core::Core;
use crate::error::CoreError;
use crate::fsutil::now_iso;
use crate::paths::Paths;
use crate::protocol::{
    ConversationSource, SearchConversationHit, SearchQueryResult, SearchSessionHit, methods,
};
use crate::registry::Registry;
use crate::turns;
use crate::types::{Ir, TurnRecord};
use crate::workspace_id::is_safe_segment;
use crate::workspace_store;

#[cfg(test)]
mod tests;

/// 종류(세션·대화)마다 돌려주는 건수 상한.
pub const MAX_HITS: usize = 100;
const CONTEXT_BEFORE: usize = 40;
const CONTEXT_AFTER: usize = 80;

/// 비교용으로 글자 하나를 바꾼다: 소문자로 바꾸고(`İ` → `i̇`처럼 둘이 될 수 있다), 끝 시그마 `ς`는 `σ`로 합친다.
/// 문자열 통째로 소문자로 바꾸면 `ΟΣ`의 `Σ`가 앞뒤에 따라 `ς`가 되어 글자별로 바꾼 본문(`οσ`)과 어긋나므로, 검색어와
/// 본문 모두 이 함수로 글자별로 바꾼다.
fn fold(c: char) -> impl Iterator<Item = char> {
    c.to_lowercase().map(|l| if l == 'ς' { 'σ' } else { l })
}

/// 찾는 글(비교용으로 바꾼 것). 공백뿐이면 `None`.
fn needle(text: &str) -> Option<String> {
    let t = text.trim();
    (!t.is_empty()).then(|| t.chars().flat_map(fold).collect())
}

/// `text`에서 `needle`(`needle()`가 바꾼 글)이 처음 나오는 대목을 한 줄로 돌려준다. 없으면 `None`.
/// 본문도 글자마다 같은 방식(`fold`)으로 바꿔 비교하고 맞은 자리는 원문의 글자 위치로 되돌린다(`İ`처럼 소문자가 두 글자가
/// 되는 글자가 앞에 있어도 대목이 어긋나지 않는다).
pub fn excerpt(text: &str, needle: &str) -> Option<String> {
    let needle: Vec<char> = needle.chars().collect();
    let chars: Vec<char> = text.chars().collect();
    let mut lower: Vec<char> = Vec::with_capacity(chars.len());
    let mut origin: Vec<usize> = Vec::with_capacity(chars.len());
    for (i, c) in chars.iter().enumerate() {
        for l in fold(*c) {
            lower.push(l);
            origin.push(i);
        }
    }
    let first = *needle.first()?;
    let at = (0..lower.len().checked_sub(needle.len())? + 1)
        .find(|&k| lower[k] == first && lower[k..k + needle.len()] == needle[..])?;
    let match_start = origin[at];
    let match_end = origin[at + needle.len() - 1] + 1;
    let start = match_start.saturating_sub(CONTEXT_BEFORE);
    let end = (match_end + CONTEXT_AFTER).min(chars.len());
    let body: String = chars[start..end].iter().collect();
    let body = body.split_whitespace().collect::<Vec<_>>().join(" ");
    Some(format!(
        "{}{body}{}",
        if start > 0 { "…" } else { "" },
        if end < chars.len() { "…" } else { "" }
    ))
}

fn ir_texts(ir: &Ir) -> Vec<String> {
    let mut v: Vec<String> = vec![ir.intent.goal.clone()];
    v.extend(ir.intent.role.clone());
    v.extend(ir.intent.constraints.iter().flatten().cloned());
    for d in &ir.decisions {
        v.push(format!("{} {}", d.topic, d.choice));
        v.extend(d.rationale.clone());
    }
    for f in &ir.files {
        v.push(f.path.clone());
        v.extend(f.summary.clone());
    }
    for c in &ir.commands {
        v.push(c.cmd.clone());
        v.extend(c.summary.clone());
    }
    for t in &ir.tests {
        v.push(t.name.clone());
        v.extend(t.failure_summary.clone());
    }
    for p in &ir.pending {
        v.push(p.task.clone());
        v.extend(p.blockers.iter().flatten().cloned());
        v.extend(p.next_step.clone());
    }
    v
}

fn first_hit(texts: &[String], needle: &str) -> Option<String> {
    texts.iter().find_map(|t| excerpt(t, needle))
}

/// 스냅샷의 보관 시각(머리줄 `archivedAt`)과 요약, 흡수된 턴. 보관 시각이 없으면 요약을 마지막으로 고친 시각을 쓴다.
fn read_snapshot(path: &Path) -> Option<(String, Ir, Vec<TurnRecord>)> {
    let text = std::fs::read(path)
        .ok()
        .map(|b| String::from_utf8_lossy(&b).into_owned())?;
    let mut lines = text.split('\n');
    let head: serde_json::Value = serde_json::from_str(lines.next()?).ok()?;
    if head.get("type").and_then(|t| t.as_str()) != Some("ir_snapshot") {
        return None;
    }
    let ir: Ir = serde_json::from_value(head.get("ir")?.clone()).ok()?;
    let archived_at = head
        .get("archivedAt")
        .and_then(|a| a.as_str())
        .map_or_else(|| ir.meta.updated_at.clone(), str::to_owned);
    let turns = lines
        .filter_map(|l| serde_json::from_str::<TurnRecord>(l).ok())
        .collect();
    Some((archived_at, ir, turns))
}

fn turn_texts(t: &TurnRecord) -> [&str; 2] {
    [&t.user, &t.assistant_body]
}

fn search_one(
    paths: &Paths,
    ws: &str,
    needle: &str,
    sessions: &mut Vec<SearchSessionHit>,
    conversations: &mut Vec<SearchConversationHit>,
) {
    let Ok(doc) = workspace_store::read_workspace(paths, ws, &now_iso()) else {
        return;
    };
    let ws_title = doc.title().unwrap_or_default().to_owned();
    let metas = doc.sessions();
    let name_of = |session_id: &str, fallback: &str| -> String {
        metas
            .iter()
            .find(|s| s.session_id == session_id)
            .and_then(|s| s.title.clone())
            .unwrap_or_else(|| fallback.to_owned())
    };

    for s in &metas {
        if sessions.len() >= MAX_HITS {
            break;
        }
        if let Some(title) = s.title.as_deref().filter(|t| excerpt(t, needle).is_some()) {
            sessions.push(SearchSessionHit {
                workspace_id: ws.to_owned(),
                session_id: s.session_id.clone(),
                title: title.to_owned(),
                workspace_title: ws_title.clone(),
                updated_at: crate::sessions::list::last_active(s).to_owned(),
            });
        }
    }

    // 대화 건수가 상한에 닿으면 더 읽지 않는다.
    let full = |c: &Vec<SearchConversationHit>| c.len() >= MAX_HITS;

    // 원문 턴(최근, 새것부터).
    if !full(conversations)
        && let Ok(all) = turns::read_all(&paths.turns_jsonl(ws))
    {
        for t in all.iter().rev() {
            if full(conversations) {
                break;
            }
            let texts: Vec<String> = turn_texts(t).iter().map(|s| (*s).to_owned()).collect();
            if let Some(ex) = first_hit(&texts, needle) {
                conversations.push(SearchConversationHit {
                    source: ConversationSource::Turn,
                    workspace_id: ws.to_owned(),
                    session_id: Some(t.session_id.clone()),
                    turn_id: Some(t.id.clone()),
                    snapshot_name: None,
                    title: name_of(&t.session_id, t.model.display_name()),
                    excerpt: ex,
                    updated_at: t.completed_at.clone(),
                });
            }
        }
    }

    // 요약.
    if !full(conversations)
        && let Ok(Some(ir)) = crate::ir::read(&paths.ir_json(ws))
        && let Some(ex) = first_hit(&ir_texts(&ir), needle)
    {
        conversations.push(SearchConversationHit {
            source: ConversationSource::Ir,
            workspace_id: ws.to_owned(),
            session_id: None,
            turn_id: None,
            snapshot_name: None,
            title: ws_title.clone(),
            excerpt: ex,
            updated_at: ir.meta.updated_at.clone(),
        });
    }

    // 스냅샷(새것부터). 요약과 그때 흡수된 턴을 함께 본다. 상한에 닿았으면 폴더 목록도 읽지 않는다.
    let snapshots = if full(conversations) {
        vec![]
    } else {
        turns::list_snapshots(&paths.archive_dir(ws))
    };
    for path in snapshots {
        if full(conversations) {
            break;
        }
        let Some((archived_at, ir, snap_turns)) = read_snapshot(&path) else {
            continue;
        };
        let mut texts = ir_texts(&ir);
        for t in &snap_turns {
            texts.extend(turn_texts(t).iter().map(|s| (*s).to_owned()));
        }
        if let Some(ex) = first_hit(&texts, needle) {
            conversations.push(SearchConversationHit {
                source: ConversationSource::Snapshot,
                workspace_id: ws.to_owned(),
                session_id: None,
                turn_id: None,
                snapshot_name: path.file_name().map(|n| n.to_string_lossy().into_owned()),
                title: ws_title.clone(),
                excerpt: ex,
                updated_at: archived_at,
            });
        }
    }
}

/// 디스크만 읽는 동기 검색(시험이 직접 부른다).
pub fn search_blocking(paths: &Paths, text: &str, workspace_ids: &[String]) -> SearchQueryResult {
    let mut out = SearchQueryResult {
        sessions: vec![],
        conversations: vec![],
    };
    let Some(needle) = needle(text) else {
        return out;
    };
    let mut seen = std::collections::HashSet::new();
    for ws in workspace_ids {
        if out.sessions.len() >= MAX_HITS && out.conversations.len() >= MAX_HITS {
            break;
        }
        if !is_safe_segment(ws) || !seen.insert(ws.as_str()) {
            continue;
        }
        search_one(
            paths,
            ws,
            &needle,
            &mut out.sessions,
            &mut out.conversations,
        );
    }
    out
}

/// 요청한 화면이 연 워크스페이스(`host.workspaces.set`)와 요청 id의 교집합을 검색한다(요청한 순서, 겹치면 한 번).
/// 화면 연결이 아니거나 이미 끊긴 화면이면 열린 범위를 알 수 없으므로 거절한다.
pub async fn query(
    core: &Core,
    host_id: Option<&str>,
    text: String,
    workspace_ids: Vec<String>,
) -> Result<SearchQueryResult, CoreError> {
    let open = host_id
        .and_then(|h| core.host(h))
        .map(|h| h.workspaces)
        .ok_or_else(|| CoreError::not_allowed("search.query는 워크스페이스를 연 화면만 부른다"))?;
    let ids: Vec<String> = workspace_ids
        .into_iter()
        .filter(|w| open.contains(w))
        .collect();
    let paths = core.paths().clone();
    tokio::task::spawn_blocking(move || search_blocking(&paths, &text, &ids))
        .await
        .map_err(|e| CoreError::failed(format!("검색이 멈췄다: {e}")))
}

pub fn register(r: &mut Registry) {
    r.handle::<methods::SearchQuery, _, _>(|ctx, p| async move {
        query(
            &ctx.core,
            ctx.conn.host_id.as_deref(),
            p.text,
            p.workspace_ids,
        )
        .await
    });
}
