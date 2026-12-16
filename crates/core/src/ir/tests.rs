use serde::Deserialize;

use super::*;

#[derive(Deserialize)]
struct Golden {
    prompts: Vec<PromptCase>,
    parsed: Vec<ParseCase>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PromptCase {
    from_model: Harness,
    workspace_path: String,
    turns: Vec<TurnRecord>,
    #[serde(rename = "currentIR")]
    current_ir: Option<Ir>,
    prompt: String,
}

#[derive(Deserialize)]
struct ParseCase {
    output: String,
    body: Option<Body>,
}

fn golden() -> Golden {
    serde_json::from_str(include_str!("../../tests/golden/ir/reference.json")).unwrap()
}

#[test]
fn prompts_match_typescript_reference() {
    for case in golden().prompts {
        assert_eq!(
            prompt(
                case.from_model,
                &case.workspace_path,
                &case.turns,
                case.current_ir.as_ref()
            ),
            case.prompt
        );
    }
}

#[test]
fn parser_matches_typescript_reference() {
    for case in golden().parsed {
        assert_eq!(parse_output(&case.output), case.body, "{}", case.output);
    }
}

#[test]
fn batch_counts_formatted_bytes_and_keeps_first_oversized_turn() {
    let mut turn = golden().prompts.remove(0).turns.remove(0);
    turn.assistant_body = "한".repeat(64 * 1024 / 3);
    let small = TurnRecord {
        assistant_body: "short".into(),
        ..turn.clone()
    };
    let records = [turn, small];
    assert_eq!(batch(&records), &records[..1]);
}

#[test]
fn new_ir_keeps_existing_identity_and_creation_time() {
    let previous = golden().prompts.remove(0).current_ir.unwrap();
    let body = parse_output(r#"{"intent":{"goal":"latest"}}"#).unwrap();
    let next = body.assemble(
        "new-id",
        "/moved/project",
        Harness::Agy,
        Some(&previous),
        "2026-01-03T00:00:00.000Z",
    );
    assert_eq!(next.context_id, previous.context_id);
    assert_eq!(next.meta.created_at, previous.meta.created_at);
    assert_eq!(next.meta.updated_at, "2026-01-03T00:00:00.000Z");
    assert_eq!(next.meta.workspace_path, "/moved/project");
    assert_eq!(next.meta.last_model, Harness::Agy);
}

#[test]
fn fence_inside_a_json_string_falls_back_to_the_whole_output() {
    // The fence inside the string holds `{}`, which is not IR.
    let output = r#"{"intent":{"goal":"g"},"files":[{"path":"a.rs","summary":"예: ```rs\nfn f() {}\n```"}]}"#;
    let body = parse_output(output).expect("펜스 안이 IR이 아니면 원문 전체로 다시 맞춘다");
    assert_eq!(
        body.files[0].summary.as_deref(),
        Some("예: ```rs\nfn f() {}\n```")
    );
}

#[test]
fn objects_without_ir_keys_never_pass_for_a_later_json_fence() {
    for output in [
        // The first fence has no object.
        "Note {} here\n```diff\n- a\n+ b\n```\n```json\n{\"intent\":{\"goal\":\"g\"}}\n```",
        // The first fence has an object, but not an IR one.
        "```diff\n+ const a = {};\n```\n```json\n{\"intent\":{\"goal\":\"g\"}}\n```",
    ] {
        let body = parse_output(output).expect("뒤 json 펜스를 받는다");
        assert_eq!(body.intent.goal, "g", "{output}");
    }
}

#[test]
fn unfenced_output_skips_leading_objects_without_ir_keys() {
    let output = "Sorry {} and {\"error\":\"x\"}, then {\"intent\":{\"goal\":\"g\"}}";
    assert_eq!(parse_output(output).unwrap().intent.goal, "g");
    assert_eq!(parse_output("{\"error\":\"rate limited\"}"), None);
}

#[test]
fn fallback_without_any_ir_key_is_invalid() {
    assert_eq!(parse_output("```diff\n- a\n```\n{\"a\":1}"), None);
}
