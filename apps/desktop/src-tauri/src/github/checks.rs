//! PR의 검사(checks) 결과를 한 줄 상태와 항목 목록으로 줄인다.
//!
//! `gh ... --json statusCheckRollup`의 항목은 두 종류다. `CheckRun`(`status`·`conclusion`)과 `StatusContext`(`state`).
//! 실패가 하나라도 있으면 `failed`, 아니면 끝나지 않은 것이 하나라도 있으면 `pending`, 아니면 `passed`다. 항목이 없으면 `none`.

use serde::Serialize;
use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Checks {
    Passed,
    Pending,
    Failed,
    None,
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

fn text<'a>(v: &'a Value, key: &str) -> &'a str {
    v.get(key).and_then(Value::as_str).unwrap_or("")
}

fn item(v: &Value) -> Option<CheckItem> {
    let (name, state, url) = match text(v, "__typename") {
        "CheckRun" => {
            let state = if text(v, "status") != "COMPLETED" {
                ItemState::Pending
            } else {
                match text(v, "conclusion") {
                    "SUCCESS" | "NEUTRAL" => ItemState::Passed,
                    "SKIPPED" => ItemState::Skipped,
                    _ => ItemState::Failed,
                }
            };
            (text(v, "name"), state, text(v, "detailsUrl"))
        }
        "StatusContext" => {
            let state = match text(v, "state") {
                "SUCCESS" => ItemState::Passed,
                "PENDING" | "EXPECTED" => ItemState::Pending,
                _ => ItemState::Failed,
            };
            (text(v, "context"), state, text(v, "targetUrl"))
        }
        _ => return None,
    };
    Some(CheckItem {
        name: name.to_string(),
        state,
        url: (!url.is_empty()).then(|| url.to_string()),
    })
}

pub fn items(rollup: &Value) -> Vec<CheckItem> {
    rollup
        .as_array()
        .map(|a| a.iter().filter_map(item).collect())
        .unwrap_or_default()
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

/// `statusCheckRollup` 값 하나에서 한 줄 상태.
pub fn rollup(value: &Value) -> Checks {
    summarize(&items(value))
}
