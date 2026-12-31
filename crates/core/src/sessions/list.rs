//! 세션 활동 판정(spec/03 7.5절), 목록 거름·정렬과 트리 순서(spec/02 2.1절).

use std::collections::HashSet;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::Value;

use crate::types::{SessionActivity, SessionMeta};

/// 진행 중인데 이만큼 출력이 없으면 '모름'.
pub const SILENCE_MS: u64 = 60_000;

/// 판정 재료(밀리초 시각).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ActivityInput {
    /// 마지막 턴 시작 표시(`turn-start.json`의 `at`).
    pub start_at: Option<u64>,
    /// 마지막 턴 종료 표시(`turn-signal.json`의 `at`).
    pub end_at: Option<u64>,
    /// 그 종료가 실패 종료인가(`turn-signal.json`의 `failed`).
    pub end_failed: bool,
    /// 마지막 PTY 출력. 없으면 시작 시각을 쓴다.
    pub last_output_at: Option<u64>,
    /// 사용자가 마지막으로 연 시각(`lastOpenedAt`). 없으면 연 적이 없다.
    pub viewed_at: Option<u64>,
}

/// 진행 중(시작이 종료보다 늦음) → 60초 넘게 출력이 없으면 모름. 아니면 종료가 열람보다 늦으면 완료(실패 종료면 실패),
/// 그 밖은 표시 없음.
pub fn compute_activity(i: ActivityInput, now: u64) -> SessionActivity {
    let running = i.start_at.is_some_and(|s| i.end_at.is_none_or(|e| s > e));
    if !running {
        return match i.end_at {
            Some(e) if i.viewed_at.is_none_or(|v| e > v) => {
                if i.end_failed {
                    SessionActivity::Failed
                } else {
                    SessionActivity::Done
                }
            }
            _ => SessionActivity::Idle,
        };
    }
    let last = i.last_output_at.or(i.start_at).unwrap_or(0);
    if now.saturating_sub(last) >= SILENCE_MS {
        SessionActivity::Unknown
    } else {
        SessionActivity::Running
    }
}

pub fn ms(t: SystemTime) -> u64 {
    t.duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

pub fn now_ms() -> u64 {
    ms(SystemTime::now())
}

/// ISO 8601 시각 → 밀리초. 못 읽으면 `None`.
pub fn iso_ms(s: &str) -> Option<u64> {
    let t = time::OffsetDateTime::parse(s, &time::format_description::well_known::Rfc3339).ok()?;
    u64::try_from(t.unix_timestamp_nanos() / 1_000_000).ok()
}

/// 표시 파일의 `at`(밀리초 수). 없거나 깨졌으면 `None`.
pub fn read_at(path: &Path) -> Option<u64> {
    read_json(path).and_then(|v| at_of(&v))
}

/// 턴 종료 표시의 시각과 실패 종료 여부.
pub fn read_signal(path: &Path) -> (Option<u64>, bool) {
    let Some(v) = read_json(path) else {
        return (None, false);
    };
    (at_of(&v), v.get("failed") == Some(&Value::Bool(true)))
}

fn read_json(path: &Path) -> Option<Value> {
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

fn at_of(v: &Value) -> Option<u64> {
    v.get("at")?
        .as_f64()
        .filter(|f| f.is_finite() && *f >= 0.0)
        .map(|f| f as u64)
}

/// 마지막 활동 시각: 마지막 대화, 없으면 생성 시각.
pub fn last_active(m: &SessionMeta) -> &str {
    m.last_chatted_at.as_deref().unwrap_or(&m.created_at)
}

/// 목록 거름·정렬: 정리된 서브를 빼고, 열린 것(`closedAt` 없음) 먼저, 그 안에서 마지막 활동 내림차순.
pub fn filter_and_sort(sessions: Vec<SessionMeta>) -> Vec<SessionMeta> {
    let mut v: Vec<SessionMeta> = sessions
        .into_iter()
        .filter(|s| s.cleaned_at.is_none())
        .collect();
    v.sort_by(|a, b| {
        let (aa, ba) = (a.closed_at.is_none(), b.closed_at.is_none());
        ba.cmp(&aa).then_with(|| last_active(b).cmp(last_active(a)))
    });
    v
}

/// 트리 순서: 루트(부모가 없거나 이 목록에 없는 고아, 자기 자신을 부모로 가리키는 줄) 바로 뒤에 그 아래 세션을 깊이 우선으로
/// 놓는다. 서로를 부모로 가리켜 루트에서 닿지 않는 줄은 뒤에 루트처럼 놓는다. 모든 줄이 한 번씩 나온다.
pub fn tree_order(sessions: &[SessionMeta]) -> Vec<SessionMeta> {
    let has = |id: &str| sessions.iter().any(|s| s.session_id == id);
    let is_root = |s: &SessionMeta| match &s.parent_session_id {
        None => true,
        Some(p) => p == &s.session_id || !has(p),
    };
    let mut seen = HashSet::new();
    let mut out = vec![];
    for top in sessions.iter().filter(|s| is_root(s)).chain(sessions) {
        let mut stack = vec![top];
        while let Some(s) = stack.pop() {
            if !seen.insert(s.session_id.as_str()) {
                continue;
            }
            out.push(s.clone());
            let below = |c: &&SessionMeta| c.parent_session_id.as_ref() == Some(&s.session_id);
            stack.extend(sessions.iter().rev().filter(below));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::harness::Harness;

    fn meta(id: &str, parent: Option<&str>, closed: bool, chatted: &str) -> SessionMeta {
        SessionMeta {
            session_id: id.into(),
            model: Some(Harness::Claude),
            model_session_id: None,
            prior_model_session_ids: None,
            hermes_home: None,
            launch_args: None,
            created_at: "2026-01-01T00:00:00.000Z".into(),
            closed_at: closed.then(|| "2026-01-02T00:00:00.000Z".into()),
            title: None,
            pending_harness_title: None,
            kind: None,
            shell: None,
            last_chatted_at: Some(chatted.into()),
            sub_model: None,
            sub_effort: None,
            parent_session_id: parent.map(Into::into),
            agent_name: None,
            agent_role: None,
            isolated: None,
            last_opened_at: None,
            cleaned_at: None,
            merged_at: None,
            round_kept_at: None,
            board_hidden_at: None,
            pinned_at: None,
        }
    }

    // 잡는 결함: 활동 값의 경계(시작=종료, 60초 정확히, 열람 뒤 종료)가 어긋나 화면이 '진행 중'에 멈추거나 '완료' · '실패'가
    // 꺼지지 않는다. 실패 종료가 '완료'로 보이거나, 본 뒤에도 '실패'가 남는다.
    #[test]
    fn activity_boundaries() {
        let at = |start, end, failed, out, viewed, now| {
            compute_activity(
                ActivityInput {
                    start_at: start,
                    end_at: end,
                    end_failed: failed,
                    last_output_at: out,
                    viewed_at: viewed,
                },
                now,
            )
        };
        let a = |start, end, out, viewed, now| at(start, end, false, out, viewed, now);
        use SessionActivity::*;
        assert_eq!(a(None, None, None, None, 0), Idle);
        assert_eq!(
            a(Some(10), Some(10), None, None, 20),
            Done,
            "종료 = 시작이면 끝남"
        );
        assert_eq!(a(Some(10), Some(20), None, Some(20), 30), Idle, "본 뒤");
        assert_eq!(a(Some(10), Some(20), None, Some(19), 30), Done);
        assert_eq!(at(Some(10), Some(20), true, None, Some(19), 30), Failed);
        assert_eq!(
            at(Some(10), Some(20), true, None, Some(20), 30),
            Idle,
            "실패도 본 뒤에는 표시 없음"
        );
        assert_eq!(
            at(Some(30), Some(20), true, Some(40), None, 41),
            Running,
            "실패 뒤 새 턴은 진행 중"
        );
        assert_eq!(
            a(Some(30), Some(20), Some(40), None, 40 + SILENCE_MS - 1),
            Running
        );
        assert_eq!(
            a(Some(30), Some(20), Some(40), None, 40 + SILENCE_MS),
            Unknown
        );
        assert_eq!(
            a(Some(30), None, None, None, 30 + SILENCE_MS),
            Unknown,
            "출력 없으면 시작 시각"
        );
    }

    // 잡는 결함: 정리된 서브가 목록에 남거나, 닫힌 세션이 열린 세션보다 앞에 오거나, 서브가 부모 뒤가 아닌 자리에 놓인다.
    // 고아 서브나 오케스트레이터의 서브, 서로를 부모로 가리키는 줄이 목록에서 사라지거나 두 번 나온다.
    #[test]
    fn list_order_and_tree() {
        let mut cleaned = meta("c", Some("m"), true, "2026-01-09T00:00:00.000Z");
        cleaned.cleaned_at = Some("x".into());
        let v = filter_and_sort(vec![
            meta("old", None, true, "2026-01-01T00:00:00.000Z"),
            meta("m", None, false, "2026-01-02T00:00:00.000Z"),
            meta("s", Some("m"), true, "2026-01-08T00:00:00.000Z"),
            meta("orphan", Some("gone"), true, "2026-01-07T00:00:00.000Z"),
            cleaned,
            meta("n", None, true, "2026-01-05T00:00:00.000Z"),
            meta("s-sub", Some("s"), true, "2026-01-06T00:00:00.000Z"),
            meta("s2", Some("m"), true, "2026-01-04T00:00:00.000Z"),
            meta("loop1", Some("loop2"), true, "2026-01-03T00:00:00.000Z"),
            meta("loop2", Some("loop1"), true, "2026-01-02T00:00:00.000Z"),
        ]);
        let ids: Vec<_> = tree_order(&v).into_iter().map(|s| s.session_id).collect();
        assert_eq!(
            ids,
            [
                "m", "s", "s-sub", "s2", "orphan", "n", "old", "loop1", "loop2"
            ]
        );
    }
}
