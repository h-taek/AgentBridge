use std::collections::HashMap;

use serde_json::Value;
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

use crate::{
    harness::Harness,
    types::{UsageGroup, UsageGroupId, UsageSnapshot, UsageStatus, UsageWindow, UsageWindowId},
};

pub(super) fn iso_ms(value: &Value) -> Option<u64> {
    let date = OffsetDateTime::parse(value.as_str()?, &Rfc3339).ok()?;
    u64::try_from(date.unix_timestamp_nanos().div_euclid(1_000_000)).ok()
}

fn window(id: UsageWindowId, used: f64, resets_at: Option<u64>) -> UsageWindow {
    UsageWindow {
        id,
        used_percent: used.clamp(0.0, 100.0),
        resets_at,
    }
}

const WINDOWS: [UsageWindowId; 2] = [UsageWindowId::Session, UsageWindowId::Weekly];

fn claude(raw: &Value) -> Vec<UsageWindow> {
    WINDOWS
        .into_iter()
        .zip(["five_hour", "seven_day"])
        .filter_map(|(id, key)| {
            let src = &raw[key];
            Some(window(
                id,
                src["utilization"].as_f64()?,
                iso_ms(&src["resets_at"]),
            ))
        })
        .collect()
}

fn codex(raw: &Value) -> Vec<UsageWindow> {
    let mut windows: Vec<UsageWindow> = Vec::new();
    for (position, key) in WINDOWS
        .into_iter()
        .zip(["primary_window", "secondary_window"])
    {
        let src = &raw["rate_limit"][key];
        let Some(used) = src["used_percent"].as_f64() else {
            continue;
        };
        let duration = src["limit_window_seconds"].as_f64().unwrap_or_default();
        let near = |seconds| (seconds * 0.95..=seconds * 1.05).contains(&duration);
        let id = if duration <= 0.0 {
            position
        } else if near(18_000.0) {
            UsageWindowId::Session
        } else if near(604_800.0) {
            UsageWindowId::Weekly
        } else {
            continue;
        };
        if !windows.iter().any(|w| w.id == id) {
            let ms = src["reset_at"]
                .as_f64()
                .map(|s| s * 1000.0)
                .filter(|ms| (0.0..u64::MAX as f64).contains(ms));
            windows.push(window(id, used, ms.map(|ms| ms as u64)));
        }
    }
    windows
}

fn agy(raw: &Value) -> Vec<UsageGroup> {
    let mut buckets = HashMap::new();
    for group in raw["groups"].as_array().into_iter().flatten() {
        for bucket in group["buckets"].as_array().into_iter().flatten() {
            if let Some(id) = bucket["bucketId"].as_str() {
                buckets.entry(id).or_insert(bucket);
            }
        }
    }
    [
        (UsageGroupId::Gemini, ["gemini-5h", "gemini-weekly"]),
        (UsageGroupId::ThirdParty, ["3p-5h", "3p-weekly"]),
    ]
    .into_iter()
    .filter_map(|(id, keys)| {
        let windows: Vec<_> = WINDOWS
            .into_iter()
            .zip(keys)
            .filter_map(|(window_id, key)| {
                let bucket = buckets.get(key)?;
                let used = (1.0 - bucket["remainingFraction"].as_f64()?) * 100.0;
                Some(window(window_id, used, iso_ms(&bucket["resetTime"])))
            })
            .collect();
        (!windows.is_empty()).then_some(UsageGroup { id, windows })
    })
    .collect()
}

/// Normalizes vendor windows while keeping their precision for quota decisions.
pub fn normalize(cli: Harness, raw: &Value, fetched_at: u64) -> UsageSnapshot {
    let mut snap = UsageSnapshot {
        cli,
        plan_name: None,
        windows: Vec::new(),
        groups: None,
        fetched_at,
        status: UsageStatus::Unsupported,
    };
    match cli {
        Harness::Opencode | Harness::Hermes => unreachable!("사용량을 조회하지 않는다"),
        Harness::Claude => snap.windows = claude(raw),
        Harness::Codex => {
            snap.windows = codex(raw);
            snap.plan_name = raw["plan_type"].as_str().map(str::to_owned);
        }
        Harness::Agy => {
            let groups = agy(raw);
            if let Some(g) = groups.iter().find(|g| g.id == UsageGroupId::Gemini) {
                snap.windows.clone_from(&g.windows);
            }
            snap.groups = Some(groups);
        }
    }
    if !snap.windows.is_empty() || snap.groups.as_ref().is_some_and(|g| !g.is_empty()) {
        snap.status = UsageStatus::Ok;
    }
    snap
}

/// Preserves the established one-decimal display snapshot sent to hosts.
pub(super) fn for_display(mut snapshot: UsageSnapshot) -> UsageSnapshot {
    let grouped = snapshot
        .groups
        .iter_mut()
        .flatten()
        .flat_map(|group| &mut group.windows);
    for window in snapshot.windows.iter_mut().chain(grouped) {
        window.used_percent = (window.used_percent * 10.0).round() / 10.0;
    }
    snapshot
}
