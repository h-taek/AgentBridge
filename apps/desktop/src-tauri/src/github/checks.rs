//! PR의 검사(checks) 결과를 한 줄 상태와 항목 목록으로 줄인다.
//!
//! `gh ... --json statusCheckRollup`의 항목은 두 종류다. `CheckRun`(`status`·`conclusion`)과 `StatusContext`(`state`).
//! 실패가 하나라도 있으면 `failed`, 아니면 끝나지 않은 것이 하나라도 있으면 `pending`, 아니면 `passed`다. 항목이 없으면 `none`.
//! 응답을 해석하지 못하면(배열이 아님 · 모르는 종류 · 낯선·빈 상태 값 · 필요한 값이 없음) `unreadable`이다. 빈 목록으로 읽으면 '검사 없음'으로 보여
//! 병합 단추가 켜지므로, 읽지 못한 것은 읽지 못했다고 알린다.

use serde::Serialize;
use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Checks {
    Passed,
    Pending,
    Failed,
    None,
    Unreadable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ItemState {
    Passed,
    Pending,
    Failed,
    Skipped,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CheckItem {
    pub name: String,
    pub state: ItemState,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

/// 문자열 값. 없거나 문자열이 아니면 `None`이다(읽지 못한 것).
fn text<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key).and_then(Value::as_str)
}

/// `gh`가 내는 값만 안다. 낯선 값(새로 생긴 상태 · 빈 값)은 진행 중으로 짐작하지 않고 `None`(읽지 못함)이다 — 병합 단추가
/// 켜지는 쪽으로 틀리면 안 된다.
fn item(v: &Value) -> Option<CheckItem> {
    let (name, state, url) = match text(v, "__typename")? {
        "CheckRun" => {
            let state = match text(v, "status")? {
                "COMPLETED" => match text(v, "conclusion")? {
                    "SUCCESS" | "NEUTRAL" => ItemState::Passed,
                    "SKIPPED" => ItemState::Skipped,
                    "FAILURE" | "TIMED_OUT" | "CANCELLED" | "ACTION_REQUIRED"
                    | "STARTUP_FAILURE" | "STALE" => ItemState::Failed,
                    _ => return None,
                },
                "QUEUED" | "IN_PROGRESS" | "PENDING" | "WAITING" | "REQUESTED" => {
                    ItemState::Pending
                }
                _ => return None,
            };
            (text(v, "name")?, state, text(v, "detailsUrl").unwrap_or(""))
        }
        "StatusContext" => {
            let state = match text(v, "state")? {
                "SUCCESS" => ItemState::Passed,
                "PENDING" | "EXPECTED" => ItemState::Pending,
                "FAILURE" | "ERROR" => ItemState::Failed,
                _ => return None,
            };
            (
                text(v, "context")?,
                state,
                text(v, "targetUrl").unwrap_or(""),
            )
        }
        _ => return None,
    };
    Some(CheckItem {
        name: name.to_string(),
        state,
        url: (!url.is_empty()).then(|| url.to_string()),
    })
}

/// 검사 항목들. `null`은 검사가 없는 것이고, 배열이 아니거나 항목 하나라도 해석하지 못하면 `None`(읽지 못함)이다.
pub fn items(rollup: &Value) -> Option<Vec<CheckItem>> {
    match rollup {
        Value::Null => Some(Vec::new()),
        Value::Array(a) => a.iter().map(item).collect(),
        _ => None,
    }
}

pub fn summarize(items: &[CheckItem]) -> Checks {
    if items.iter().any(|i| i.state == ItemState::Failed) {
        Checks::Failed
    } else if items.iter().any(|i| i.state == ItemState::Pending) {
        Checks::Pending
    } else if items.is_empty() {
        Checks::None
    } else {
        Checks::Passed
    }
}

/// `statusCheckRollup` 값 하나에서 한 줄 상태. 값이 없거나(`None`) 해석하지 못하면 `unreadable`이다.
pub fn rollup(value: Option<&Value>) -> Checks {
    value
        .and_then(items)
        .map_or(Checks::Unreadable, |i| summarize(&i))
}
