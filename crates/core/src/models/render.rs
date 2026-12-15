use std::{collections::HashSet, mem::MaybeUninit};

use crate::{
    protocol::{ModelRow, ModelsTableResult},
    types::{ModelScore, UsageGroupId, UsageSnapshot, UsageWindow, UsageWindowId},
};

use super::scores::tier_name;

const SOURCE: &str = "코딩·추론·에이전트·가격: llm-stats.com (https://llm-stats.com)";

fn width(s: &str) -> usize {
    s.chars()
        .map(|c| match c as u32 {
            0x1100..=0x115f
            | 0x2e80..=0xa4cf
            | 0xac00..=0xd7a3
            | 0xf900..=0xfaff
            | 0xfe30..=0xfe6f
            | 0xff00..=0xff60
            | 0xffe0..=0xffe6
            | 0x20000..=0x3fffd => 2,
            _ => 1,
        })
        .sum()
}

fn pad(s: &str, columns: usize) -> String {
    format!("{s}{}", " ".repeat(columns.saturating_sub(width(s))))
}

pub(super) struct Clock {
    year: i32,
    month: u8,
    day: u8,
    hour: u8,
    minute: u8,
}

impl Clock {
    pub(super) fn date(&self) -> String {
        format!("{:04}-{:02}-{:02}", self.year, self.month, self.day)
    }
}

fn utc_clock(seconds: i64) -> Clock {
    let d = time::OffsetDateTime::from_unix_timestamp(seconds)
        .unwrap_or(time::OffsetDateTime::UNIX_EPOCH);
    Clock {
        year: d.year(),
        month: d.month() as u8,
        day: d.day(),
        hour: d.hour(),
        minute: d.minute(),
    }
}

pub(super) fn local_clock(seconds: i64) -> Clock {
    let mut local = MaybeUninit::<libc::tm>::uninit();
    // SAFETY: localtime_r writes the supplied tm on success, with no shared output buffer.
    let ptr = unsafe { libc::localtime_r(&seconds, local.as_mut_ptr()) };
    if ptr.is_null() {
        return utc_clock(seconds);
    }
    // SAFETY: a non-null return from localtime_r initialized local.
    let local = unsafe { local.assume_init() };
    Clock {
        year: local.tm_year + 1900,
        month: (local.tm_mon + 1) as u8,
        day: local.tm_mday as u8,
        hour: local.tm_hour as u8,
        minute: local.tm_min as u8,
    }
}

fn windows(windows: &[UsageWindow], clock: impl Fn(i64) -> Clock) -> String {
    windows
        .iter()
        .map(|w| {
            let session = w.id == UsageWindowId::Session;
            let label = if session { "5시간" } else { "주간" };
            let left = crate::usage::remaining_percent(w).round();
            let mut text = format!("{label} {left}% 남음");
            if let Some(ms) = w.resets_at {
                let t = clock((ms / 1000) as i64);
                let reset = if session {
                    format!("{:02}:{:02}", t.hour, t.minute)
                } else {
                    format!("{:02}/{:02}", t.month, t.day)
                };
                text.push_str(&format!(" ({reset} 초기화)"));
            }
            text
        })
        .collect::<Vec<_>>()
        .join(" · ")
}

fn group_label(id: UsageGroupId) -> &'static str {
    match id {
        UsageGroupId::Gemini => "Gemini 묶음",
        UsageGroupId::ThirdParty => "Claude·GPT 묶음",
    }
}

fn usage_lines(snap: &UsageSnapshot, clock: impl Fn(i64) -> Clock + Copy) -> Vec<String> {
    if let Some(groups) = &snap.groups {
        let nonempty: Vec<_> = groups.iter().filter(|g| !g.windows.is_empty()).collect();
        let columns = nonempty
            .iter()
            .map(|g| width(group_label(g.id)))
            .max()
            .unwrap_or_default()
            + 2;
        nonempty
            .into_iter()
            .map(|g| {
                format!(
                    "   {}{}",
                    pad(group_label(g.id), columns),
                    windows(&g.windows, clock)
                )
            })
            .collect()
    } else if snap.windows.is_empty() {
        Vec::new()
    } else {
        vec![format!("   {}", windows(&snap.windows, clock))]
    }
}

fn score_parts(score: &ModelScore) -> Option<[String; 5]> {
    if [
        score.coding,
        score.reasoning,
        score.agent,
        score.price_in,
        score.price_out,
    ]
    .iter()
    .all(Option::is_none)
    {
        return None;
    }
    let axis = |label, value: Option<f64>| match value {
        Some(value) => format!("{label} {value}"),
        None => format!("{label} 없음"),
    };
    let price = match (score.price_in, score.price_out) {
        (Some(input), Some(output)) => format!("가격 ${input} / ${output}"),
        _ => "가격 없음".to_owned(),
    };
    let date = &score.checked_at;
    let short = if date.len() == 10
        && date.is_ascii()
        && date.as_bytes()[4] == b'-'
        && date.as_bytes()[7] == b'-'
    {
        format!("{}/{}", &date[5..7], &date[8..])
    } else {
        date.clone()
    };
    Some([
        axis("코딩", score.coding),
        axis("추론", score.reasoning),
        axis("에이전트", score.agent),
        price,
        format!("확인 {short}"),
    ])
}

fn tiers(row: &ModelRow, scores_ok: bool) -> &'static str {
    row.tier
        .filter(|_| scores_ok)
        .map_or("등급 없음", tier_name)
}

fn render(table: &ModelsTableResult, now_ms: u64, clock: impl Fn(i64) -> Clock + Copy) -> String {
    let scores_ok = table.scores_error.is_none();
    let mut note_seen = HashSet::new();
    let mut notes = Vec::new();
    let mut has_rows = false;
    let mut blocks = Vec::new();
    for section in &table.harnesses {
        let mut head = format!("## {}", section.harness);
        let mut usage = Vec::new();
        if let Some(snap) = &section.usage {
            if let Some(plan) = snap.plan_name.as_deref().filter(|p| !p.is_empty()) {
                let mut chars = plan.chars();
                let first = chars.next().expect("nonempty plan");
                head.push_str(&format!(" — {}{}", first.to_uppercase(), chars.as_str()));
            }
            let age = now_ms.saturating_sub(snap.fetched_at) / 60_000;
            if age > 0 {
                head.push_str(&format!(" (사용량은 {age}분 전 값)"));
            }
            usage = usage_lines(snap, clock);
        }
        let mut lines = vec![head];
        lines.extend(usage);
        lines.push(String::new());
        if let Some(error) = &section.error {
            lines.push(format!("  조회 실패 ({error})"));
            blocks.push(lines.join("\n"));
            continue;
        }
        let rows = &section.models;
        has_rows |= !rows.is_empty();
        let name_width = rows
            .iter()
            .map(|row| width(&row.id))
            .max()
            .unwrap_or_default()
            + 2;
        let tier_width = rows
            .iter()
            .map(|row| width(tiers(row, scores_ok)))
            .max()
            .unwrap_or_default()
            + 2;
        let mut axis_widths = [0; 5];
        let parts: Vec<_> = rows
            .iter()
            .map(|row| {
                let score = row.score.as_ref().filter(|_| scores_ok)?;
                if let Some(note) = score.note.as_deref().filter(|n| !n.is_empty())
                    && note_seen.insert(&row.id)
                {
                    notes.push((&row.id, note, &score.checked_at));
                }
                let parts = score_parts(score)?;
                for (max, value) in axis_widths.iter_mut().zip(&parts) {
                    *max = (*max).max(width(value));
                }
                Some(parts)
            })
            .collect();
        let cells: Vec<_> = parts
            .into_iter()
            .map(|parts| {
                parts.map_or_else(
                    || "표에 없음".to_owned(),
                    |parts| {
                        parts
                            .into_iter()
                            .enumerate()
                            .map(|(i, value)| {
                                if i < 4 {
                                    pad(&value, axis_widths[i])
                                } else {
                                    value
                                }
                            })
                            .collect::<Vec<_>>()
                            .join("   ")
                    },
                )
            })
            .collect();
        let cell_width = cells.iter().map(|c| width(c)).max().unwrap_or_default();
        for (row, cells) in rows.iter().zip(cells) {
            let effort = if row.efforts.is_empty() {
                "(effort 없음)".to_owned()
            } else {
                format!("effort {}", row.efforts.join(" "))
            };
            lines.push(format!(
                "  {}{}{}   {effort}",
                pad(&row.id, name_width),
                pad(tiers(row, scores_ok), tier_width),
                pad(&cells, cell_width)
            ));
        }
        blocks.push(lines.join("\n"));
    }
    if has_rows {
        let mut foot = String::new();
        if let Some(error) = &table.scores_error {
            foot.push_str(&format!("모델표를 읽지 못했다 ({error})\n"));
        }
        foot.push_str(SOURCE);
        blocks.push(foot);
        if !notes.is_empty() {
            let columns = notes
                .iter()
                .map(|(id, _, _)| width(id))
                .max()
                .unwrap_or_default()
                + 2;
            let mut lines = vec!["비고".to_owned()];
            lines.extend(
                notes
                    .into_iter()
                    .map(|(id, note, date)| format!("  {}{note}. 확인 {date}.", pad(id, columns))),
            );
            blocks.push(lines.join("\n"));
        }
    }
    blocks.join("\n\n")
}

/// Formats the model table for agent-facing output using the local timezone.
pub fn render_table(table: &ModelsTableResult, now_ms: u64) -> String {
    render(table, now_ms, local_clock)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_typescript_golden_with_korean_display_width() {
        let input: serde_json::Value =
            serde_json::from_str(include_str!("../../tests/golden/models/table-input.json"))
                .unwrap();
        let table = serde_json::from_value(input["table"].clone()).unwrap();
        let now = input["now"].as_u64().unwrap();
        assert_eq!(
            render(&table, now, utc_clock),
            include_str!("../../tests/golden/models/table.txt")
        );
    }
}
