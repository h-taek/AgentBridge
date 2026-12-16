//! 작업 상태 IR의 저장 형식, 정제 프롬프트와 응답 파싱.

use std::io;
use std::path::Path;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::CoreError;
use crate::fsutil::atomic_write;
use crate::harness::Harness;
use crate::registry::Registry;
use crate::transcript::{js, reader::strip_control_chars};
use crate::types::{
    Ir, IrCommand, IrDecision, IrFile, IrFileStatus, IrIntent, IrMeta, IrPending, IrTest,
    IrTestStatus, TurnRecord,
};

pub fn register(_r: &mut Registry) {}

pub fn read(path: &Path) -> Result<Option<Ir>, CoreError> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(serde_json::from_slice(&bytes).ok()),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(err.into()),
    }
}

pub(crate) fn write(path: &Path, ir: &Ir) -> Result<(), CoreError> {
    Ok(atomic_write(path, &serde_json::to_vec_pretty(ir)?)?)
}

#[derive(Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Body {
    intent: IrIntent,
    decisions: Vec<IrDecision>,
    files: Vec<IrFile>,
    commands: Vec<IrCommand>,
    tests: Vec<IrTest>,
    pending: Vec<IrPending>,
}

impl Body {
    pub(crate) fn assemble(
        self,
        context_id: &str,
        workspace_path: &str,
        harness: Harness,
        previous: Option<&Ir>,
        now: &str,
    ) -> Ir {
        Ir {
            context_id: previous.map_or(context_id, |ir| &ir.context_id).into(),
            meta: IrMeta {
                created_at: previous.map_or(now, |ir| &ir.meta.created_at).into(),
                updated_at: now.into(),
                last_model: harness,
                workspace_path: workspace_path.into(),
            },
            intent: self.intent,
            decisions: self.decisions,
            files: self.files,
            commands: self.commands,
            tests: self.tests,
            pending: self.pending,
        }
    }
}

fn balanced_object(text: &str) -> Option<&str> {
    let start = text.find('{')?;
    let mut depth = 0;
    let mut quoted = false;
    let mut escaped = false;
    for (offset, c) in text[start..].char_indices() {
        if quoted {
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == '"' {
                quoted = false;
            }
            continue;
        }
        match c {
            '"' => quoted = true,
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(&text[start..start + offset + 1]);
                }
            }
            _ => {}
        }
    }
    None
}

fn text(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

fn optional_text(value: &Value) -> Option<String> {
    value.as_str().filter(|s| !s.is_empty()).map(str::to_owned)
}

fn strings(value: &Value) -> Option<Vec<String>> {
    let list: Vec<_> = value
        .as_array()?
        .iter()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect();
    (!list.is_empty()).then_some(list)
}

fn trimmed(value: &Value) -> &str {
    js::trim(text(value))
}

fn status<T: DeserializeOwned>(value: &Value, default: T) -> T {
    serde_json::from_value(value.clone()).unwrap_or(default)
}

fn tail<T>(values: &Value, cap: usize, parse: impl Fn(&Value) -> Option<T>) -> Vec<T> {
    let mut kept: Vec<_> = values
        .as_array()
        .into_iter()
        .flatten()
        .rev()
        .filter_map(parse)
        .take(cap)
        .collect();
    kept.reverse();
    kept
}

fn first_object(text: &str) -> Option<Value> {
    serde_json::from_str(balanced_object(text)?).ok()
}

const IR_KEYS: [&str; 6] = [
    "intent",
    "decisions",
    "files",
    "commands",
    "tests",
    "pending",
];

fn has_ir_key(value: &Value) -> bool {
    value
        .as_object()
        .is_some_and(|object| IR_KEYS.iter().any(|key| object.contains_key(*key)))
}

/// The first object in `text` that carries an IR key, skipping other objects.
fn ir_object(text: &str) -> Option<Value> {
    let mut rest = text;
    while let Some(start) = rest.find('{') {
        let from = &rest[start..];
        rest = match balanced_object(from).map(|span| (span, serde_json::from_str::<Value>(span))) {
            Some((_, Ok(value))) if has_ir_key(&value) => return Some(value),
            // A JSON object that is not IR: skip it whole, with what it nests.
            Some((span, Ok(_))) => &from[span.len()..],
            // Not JSON, or never closed: an object may still start inside.
            _ => &from[1..],
        };
    }
    None
}

fn select_object(output: &str) -> Option<Value> {
    // Fence insides are the odd pieces between ``` marks; the last piece is never
    // inside a closed fence. Every candidate must be IR, so an unrelated `{}` (in a
    // diff fence, a fence inside a JSON string, or leading prose) cannot pass.
    let pieces: Vec<_> = output.split("```").collect();
    let closed = &pieces[..pieces.len() - 1];
    closed
        .iter()
        .copied()
        .skip(1)
        .step_by(2)
        .filter_map(first_object)
        .find(has_ir_key)
        .or_else(|| ir_object(output))
}

pub(crate) fn parse_output(output: &str) -> Option<Body> {
    let value = select_object(output)?;
    let intent = &value["intent"];
    Some(Body {
        intent: IrIntent {
            goal: text(&intent["goal"]).into(),
            role: optional_text(&intent["role"]),
            constraints: strings(&intent["constraints"]),
        },
        decisions: tail(&value["decisions"], 5, |entry| {
            let topic = trimmed(&entry["topic"]);
            let choice = trimmed(&entry["choice"]);
            if topic.is_empty() && choice.is_empty() {
                return None;
            }
            Some(IrDecision {
                topic: topic.into(),
                choice: choice.into(),
                rationale: optional_text(&entry["rationale"]),
                ts: optional_text(&entry["ts"]),
            })
        }),
        files: tail(&value["files"], 5, |entry| {
            let path = trimmed(&entry["path"]);
            (!path.is_empty()).then(|| IrFile {
                path: path.into(),
                status: status(&entry["status"], IrFileStatus::Read),
                last_read_at: None,
                summary: optional_text(&entry["summary"]),
            })
        }),
        commands: tail(&value["commands"], 3, |entry| {
            let cmd = trimmed(&entry["cmd"]);
            (!cmd.is_empty()).then(|| IrCommand {
                cmd: cmd.into(),
                exit_code: entry["exitCode"].as_i64().and_then(|n| n.try_into().ok()),
                summary: optional_text(&entry["summary"]),
                full_output_ref: None,
            })
        }),
        tests: tail(&value["tests"], 3, |entry| {
            let name = trimmed(&entry["name"]);
            (!name.is_empty()).then(|| IrTest {
                name: name.into(),
                status: status(&entry["status"], IrTestStatus::Pending),
                failure_summary: optional_text(&entry["failureSummary"]),
            })
        }),
        pending: tail(&value["pending"], 3, |entry| {
            let task = trimmed(&entry["task"]);
            (!task.is_empty()).then(|| IrPending {
                task: task.into(),
                blockers: strings(&entry["blockers"]),
                next_step: optional_text(&entry["nextStep"]),
            })
        }),
    })
}

fn format_turn(turn: &TurnRecord, number: usize) -> String {
    use std::fmt::Write;

    let nonempty = |s: &str| !s.is_empty();
    let user = if nonempty(&turn.user) {
        &turn.user
    } else {
        "(empty input)"
    };
    let body = if nonempty(&turn.assistant_body) {
        &turn.assistant_body
    } else {
        "(no body)"
    };
    let mut text = format!(
        "### Turn {number} ({}, {})\n\nuser:\n{user}\n\nassistant:\n{body}",
        turn.model, turn.completed_at
    );
    if !turn.tool_calls.is_empty() {
        text.push_str("\n\ntoolCalls:");
        for call in &turn.tool_calls {
            write!(text, "\n- {}({})", call.tool, call.arg).expect("String formatting");
            if let Some(summary) = call.summary.as_deref().filter(|s| nonempty(s)) {
                write!(text, " — {summary}").expect("String formatting");
            }
        }
    }
    strip_control_chars(&text)
}

pub(crate) fn batch(turns: &[TurnRecord]) -> &[TurnRecord] {
    let mut size = 0;
    for (index, turn) in turns.iter().enumerate() {
        size += format_turn(turn, index + 1).len();
        if index > 0 {
            size += 2;
            if size > 64 * 1024 {
                return &turns[..index];
            }
        }
    }
    turns
}

pub(crate) fn prompt(
    from: Harness,
    workspace_path: &str,
    turns: &[TurnRecord],
    previous: Option<&Ir>,
) -> String {
    let turns_body = if turns.is_empty() {
        "(no turns to process)".into()
    } else {
        turns
            .iter()
            .enumerate()
            .map(|(index, turn)| format_turn(turn, index + 1))
            .collect::<Vec<_>>()
            .join("\n\n")
    };
    let previous = previous.map_or_else(
        || "(no previous IR — first refine)".into(),
        |ir| {
            let body = serde_json::json!({
                "intent": ir.intent, "decisions": ir.decisions, "files": ir.files,
                "commands": ir.commands, "tests": ir.tests, "pending": ir.pending
            });
            format!(
                "```json\n{}\n```",
                serde_json::to_string_pretty(&body).expect("IR serializes")
            )
        },
    );
    let mut out = String::new();
    let mut template = include_str!("prompt.txt").trim_end();
    for (key, value) in [
        ("<fromModel>", from.to_string().as_str()),
        ("<workspacePath>", workspace_path),
        ("<턴 수>", turns.len().to_string().as_str()),
        ("<턴 본문>", &turns_body),
        ("<직전 IR>", &previous),
    ] {
        let (before, after) = template.split_once(key).expect("IR prompt placeholder");
        out.push_str(before);
        out.push_str(value);
        template = after;
    }
    out.push_str(template);
    strip_control_chars(&out)
}

#[cfg(test)]
mod tests;
