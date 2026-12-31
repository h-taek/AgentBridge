//! 캐릭터 보드 판 계산(카드 선정·순서·숨김)과 `board.get`·`board.open`·`board.setHidden`, `board.changed` 모아 보내기
//! (spec/02 2.7절, spec/03 7.3절 '어느 화면에 열지').
//!
//! 주인: B3-2. 처리기는 `sessions::register`가 공유 상태와 함께 건다.
//!
//! - 열린 워크스페이스는 core에 붙은 화면이 연 워크스페이스다. 화면이 붙은 순서로 놓고, 닫힌 워크스페이스는 그 뒤에 최근
//!   대화 순으로 놓는다. 묶음 안은 세션 목록과 같은 2단 트리 순서(부모 바로 뒤에 서브)다.
//! - 카드: 도는 세션 전부, 닫힌 메인 세션 중 마지막 활동이 24시간 안인 것. 카드가 없는 워크스페이스는 마지막 활동이 2주 안인
//!   가장 최근 닫힌 메인 세션 하나. 닫힌 서브와 셸 세션은 카드가 되지 않는다. 숨김은 선정 뒤에 적용하고, 기간이 지나
//!   판에서 빠진 세션의 숨김은 푼다.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::core::{Core, HostId};
use crate::error::CoreError;
use crate::fsutil::now_iso;
use crate::protocol::{
    App, Board, BoardCard, BoardGroup, BoardOpenResult, Empty, Event, SessionRef, methods,
};
use crate::registry::Registry;
use crate::sessions::Hub;
use crate::sessions::list::{filter_and_sort, iso_ms, last_active, now_ms, tree_order};
use crate::types::SessionActivity;
use crate::workspace_store::{self, SessionPatch};

/// 닫힌 메인 세션이 판에 남는 기간.
pub const CLOSED_WINDOW_MS: u64 = 24 * 60 * 60 * 1000;
/// 카드가 없는 워크스페이스에 남기는 마지막 카드의 기간.
pub const LAST_CARD_WINDOW_MS: u64 = 14 * 24 * 60 * 60 * 1000;
/// `needsWindow` 뒤 '열 세션'을 쥐는 기간.
pub const REVEAL_WAIT: Duration = Duration::from_secs(30);
/// `board.changed`를 모으는 간격.
const COALESCE: Duration = Duration::from_millis(30);

struct PendingReveal {
    session_id: String,
    workspace_id: String,
    until: Instant,
}

#[derive(Default)]
pub(crate) struct BoardState {
    reveals: Mutex<Vec<PendingReveal>>,
    scheduled: AtomicBool,
}

/// 판을 한 번 계산한다(읽기만). 판에서 빠진 숨긴 세션 목록을 함께 돌려준다.
pub(crate) fn compute(core: &Core, hub: &Hub, now: u64) -> (Board, Vec<(String, String)>) {
    // 워크스페이스 → 그것을 연 화면 중 가장 먼저 붙은 순서.
    let mut open_seq: HashMap<String, u64> = HashMap::new();
    for h in core.hosts() {
        for w in h.workspaces {
            let e = open_seq.entry(w).or_insert(h.attached_seq);
            *e = (*e).min(h.attached_seq);
        }
    }
    let mut groups: Vec<(Option<u64>, String, usize, BoardGroup)> = vec![];
    let mut unhide = vec![];
    for (i, w) in workspace_store::list_workspaces(core.paths())
        .into_iter()
        .enumerate()
    {
        let ws = w.dir_id.clone();
        let Ok(all) = workspace_store::list_sessions(core.paths(), &ws) else {
            continue;
        };
        let sessions = tree_order(&filter_and_sort(all));
        // 닫힌 워크스페이스끼리의 순서 기준: 하니스 세션의 마지막 활동(셸 세션과 정리된 서브는 대화가 아니다).
        let latest = sessions
            .iter()
            .filter(|s| s.model.is_some())
            .map(|s| last_active(s).to_owned())
            .max()
            .unwrap_or_default();
        let mut cards: Vec<BoardCard> = vec![];
        let mut latest_closed: Option<(u64, BoardCard)> = None;
        let mut hidden_ids: Vec<String> = vec![];
        for s in &sessions {
            let Some(harness) = s.model else { continue };
            if s.board_hidden_at.is_some() {
                hidden_ids.push(s.session_id.clone());
            }
            let live = hub
                .get(&s.session_id)
                .filter(|l| !l.is_ended() && l.ws == ws);
            let card = BoardCard {
                session_id: s.session_id.clone(),
                harness,
                title: s
                    .title
                    .clone()
                    .unwrap_or_else(|| harness.display_name().to_owned()),
                parent_session_id: s.parent_session_id.clone(),
                running: live.is_some(),
                activity: live
                    .as_ref()
                    .map_or(SessionActivity::Idle, |l| hub.activity_of(core, l)),
                last_activity_at: last_active(s).to_owned(),
                hidden: s.board_hidden_at.is_some(),
            };
            if live.is_none() {
                if s.parent_session_id.is_some() {
                    continue;
                }
                let last = iso_ms(last_active(s)).unwrap_or(0);
                if now.saturating_sub(last) > CLOSED_WINDOW_MS {
                    if latest_closed.as_ref().is_none_or(|(l, _)| last > *l) {
                        latest_closed = Some((last, card));
                    }
                    continue;
                }
            }
            cards.push(card);
        }
        if cards.is_empty()
            && let Some((last, card)) = latest_closed
            && now.saturating_sub(last) <= LAST_CARD_WINDOW_MS
        {
            cards.push(card);
        }
        for id in hidden_ids {
            if !cards.iter().any(|c| c.session_id == id) {
                unhide.push((ws.clone(), id));
            }
        }
        if cards.is_empty() {
            continue;
        }
        let seq = open_seq.get(&ws).copied();
        groups.push((
            seq,
            latest,
            i,
            BoardGroup {
                workspace_id: ws,
                title: w.title,
                workspace_path: w.workspace_path,
                open: seq.is_some(),
                cards,
            },
        ));
    }
    groups.sort_by(|a, b| match (a.0, b.0) {
        (Some(x), Some(y)) => x.cmp(&y).then(a.2.cmp(&b.2)),
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (None, None) => b.1.cmp(&a.1).then(a.2.cmp(&b.2)),
    });
    (
        Board {
            groups: groups.into_iter().map(|g| g.3).collect(),
        },
        unhide,
    )
}

/// `board.changed`를 짧게 모아 한 번 보낸다.
pub(crate) fn schedule_changed(core: &Core, hub: &Arc<Hub>) {
    if hub.board.scheduled.swap(true, Ordering::SeqCst) {
        return;
    }
    let (weak, hub) = (core.downgrade(), hub.clone());
    tokio::spawn(async move {
        tokio::time::sleep(COALESCE).await;
        hub.board.scheduled.store(false, Ordering::SeqCst);
        if let Some(core) = weak.upgrade() {
            core.emit_all(Event::BoardChanged);
        }
    });
}

fn reveal(core: &Core, host: &str, sid: &str) -> bool {
    core.emit_to(
        host,
        Event::SessionReveal(SessionRef {
            session_id: sid.to_owned(),
        }),
    )
}

/// 그 세션을 열 화면(spec/03 7.3절). 데스크톱이 부르면 그 데스크톱. 익스텐션이 부르면 그 워크스페이스를 연 VS Code 창 중
/// 이 창, 없으면 마지막으로 초점을 받은 창, 초점을 받은 창이 없으면 먼저 붙은 창.
pub(crate) fn pick_host(
    core: &Core,
    requester: Option<&str>,
    app: Option<App>,
    ws: &str,
) -> Option<HostId> {
    if app == Some(App::Desktop) {
        return requester.map(str::to_owned);
    }
    let cands: Vec<_> = core
        .hosts()
        .into_iter()
        .filter(|h| h.app != Some(App::Desktop) && h.workspaces.iter().any(|w| w == ws))
        .collect();
    if let Some(r) = requester.filter(|r| cands.iter().any(|h| h.host_id == *r)) {
        return Some(r.to_owned());
    }
    cands
        .iter()
        .filter(|h| h.focus_seq > 0)
        .max_by_key(|h| h.focus_seq)
        .or_else(|| cands.iter().min_by_key(|h| h.attached_seq))
        .map(|h| h.host_id.clone())
}

/// 기한이 지난 '열 세션'을 버리고, 알린 워크스페이스의 것을 꺼낸다.
fn take_due(pend: &mut Vec<PendingReveal>, ws_ids: &[String], now: Instant) -> Vec<String> {
    pend.retain(|r| r.until > now);
    let (hit, keep): (Vec<_>, Vec<_>) = pend
        .drain(..)
        .partition(|r| ws_ids.contains(&r.workspace_id));
    *pend = keep;
    hit.into_iter().map(|r| r.session_id).collect()
}

pub(crate) fn wire(r: &mut Registry, hub: &Arc<Hub>) {
    let h = hub.clone();
    r.handle::<methods::BoardGet, _, _>(move |ctx, _p| {
        let hub = h.clone();
        async move {
            let core = ctx.core.clone();
            let (board, unhide) = compute(&core, &hub, now_ms());
            if !unhide.is_empty() && core.readonly_reason().is_none() {
                tokio::spawn(async move {
                    for (ws, sid) in unhide {
                        let patch = SessionPatch {
                            board_hidden_at: Some(None),
                            ..Default::default()
                        };
                        // 그 사이 지워진 세션이면 넘어간다.
                        if workspace_store::update_session(&core, &ws, &sid, patch)
                            .await
                            .is_ok()
                        {
                            core.session_meta_changed(&ws);
                        }
                    }
                });
            }
            Ok(board)
        }
    });

    let h = hub.clone();
    r.handle::<methods::BoardOpen, _, _>(move |ctx, p| {
        let hub = h.clone();
        async move {
            let core = &ctx.core;
            crate::sessions::check_sid(&p.session_id)?;
            let (ws, _) = hub.locate(core, &p.session_id)?;
            let target = pick_host(core, ctx.conn.host_id.as_deref(), ctx.conn.app, &ws);
            if let Some(t) = target
                && reveal(core, &t, &p.session_id)
            {
                return Ok(BoardOpenResult {
                    revealed_in: Some(t),
                    needs_window: None,
                });
            }
            let path = workspace_store::read_workspace(core.paths(), &ws, &now_iso())?
                .workspace_path()
                .unwrap_or_default()
                .to_owned();
            let mut pend = hub.board.reveals.lock().expect("reveals");
            pend.retain(|r| r.session_id != p.session_id);
            pend.push(PendingReveal {
                session_id: p.session_id.clone(),
                workspace_id: ws,
                until: Instant::now() + REVEAL_WAIT,
            });
            Ok(BoardOpenResult {
                revealed_in: None,
                needs_window: Some(path),
            })
        }
    });

    let h = hub.clone();
    r.handle::<methods::BoardSetHidden, _, _>(move |ctx, p| {
        let hub = h.clone();
        async move {
            let core = &ctx.core;
            let at = p.hidden.then(now_iso);
            let mut first_err: Option<CoreError> = None;
            for sid in &p.session_ids {
                crate::sessions::check_sid(sid)?;
            }
            for sid in &p.session_ids {
                let r = async {
                    let (ws, _) = hub.locate(core, sid)?;
                    let patch = SessionPatch {
                        board_hidden_at: Some(at.clone()),
                        ..Default::default()
                    };
                    workspace_store::update_session(core, &ws, sid, patch).await?;
                    core.session_meta_changed(&ws);
                    Ok::<(), CoreError>(())
                }
                .await;
                if let Err(e) = r {
                    first_err.get_or_insert(e);
                }
            }
            first_err.map_or(Ok(Empty {}), Err)
        }
    });

    let h = hub.clone();
    r.on_sessions_changed(move |core, _ws| {
        let hub = h.clone();
        async move { schedule_changed(&core, &hub) }
    });

    // 폴더를 알린 화면에 '열 세션'을 연다(`needsWindow` 뒤 30초 안).
    let h = hub.clone();
    r.on_host_workspaces(move |core, host, ws_ids| {
        let hub = h.clone();
        async move {
            let due = take_due(
                &mut hub.board.reveals.lock().expect("reveals"),
                &ws_ids,
                Instant::now(),
            );
            for sid in due {
                reveal(&core, &host, &sid);
            }
            schedule_changed(&core, &hub);
        }
    });

    let h = hub.clone();
    r.on_host_detached(move |core, _host| {
        let hub = h.clone();
        async move { schedule_changed(&core, &hub) }
    });
}

/// 처리기는 `sessions::register`가 공유 상태와 함께 건다.
pub fn register(_r: &mut Registry) {}

#[cfg(test)]
mod tests {
    use super::*;

    // 잡는 결함: `needsWindow` 뒤 30초가 지나 다른 창이 그 폴더를 열었는데도 옛 '열 세션'을 그 창에 연다. 다른 폴더를 연
    // 창에 연다.
    #[test]
    fn pending_reveal_only_within_wait_and_same_workspace() {
        let t0 = Instant::now();
        let p = |sid: &str, ws: &str| PendingReveal {
            session_id: sid.into(),
            workspace_id: ws.into(),
            until: t0 + REVEAL_WAIT,
        };
        let mut pend = vec![p("s1", "w1"), p("s2", "w2")];
        assert_eq!(
            take_due(&mut pend, &["w1".into()], t0 + Duration::from_secs(29)),
            ["s1"]
        );
        assert_eq!(pend.len(), 1, "다른 폴더의 것은 남는다");
        assert!(
            take_due(&mut pend, &["w2".into()], t0 + REVEAL_WAIT).is_empty(),
            "30초 뒤"
        );
        assert!(pend.is_empty());
    }
}
