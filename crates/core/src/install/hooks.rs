//! 전역 훅·허용 규칙·codex `[features]` 블록 설치·조회·제거, 옛 흔적 정리, codex 훅 신뢰 확인
//! (spec/03 10.1·10.2·12.2절, spec/02 3.1·4.5·4.6절).

use std::path::{Component, Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{Map, Value, json};

use super::{hermes, opencode};
use crate::error::CoreError;
use crate::fsutil::{atomic_write_preserving, exclusive_write};
use crate::harness::Harness;
use crate::legacy::names;
use crate::paths::HomeEnv;
use crate::protocol::InstallItem;
use crate::shell;
use crate::templates;

const TOML_MARKER_START: &str = "# Ergane BEGIN";
const TOML_MARKER_END: &str = "# Ergane END";

const MANAGED_FLAG: &str = "_ergane_managed";
const AGY_GROUP: &str = "ergane-memory";

const BLOCKED_HOME_SUBDIRS: &[&str] = &[
    ".codex",
    ".agents",
    ".gemini",
    ".claude",
    ".antigravity",
    ".antigravity-ide",
    ".antigravitycli",
];

/// 하니스별 훅 설정 파일 경로.
pub fn hook_file_path(home: &HomeEnv, harness: Harness) -> PathBuf {
    match harness {
        Harness::Claude => home.claude_dir().join("settings.json"),
        Harness::Codex => home.codex_dir().join("hooks.json"),
        Harness::Agy => home.gemini_dir().join("config").join("hooks.json"),
        Harness::Opencode => opencode::server_plugin_path(home),
        Harness::Hermes => hermes::plugin_path(home),
    }
}

/// codex 전역 `config.toml` 경로.
pub fn codex_config_toml_path(home: &HomeEnv) -> PathBuf {
    home.codex_dir().join("config.toml")
}

/// codex 전역 허용 규칙 파일(`~/.codex/rules/ergane.rules`) 경로.
pub fn codex_rules_path(home: &HomeEnv) -> PathBuf {
    home.codex_dir().join("rules").join("ergane.rules")
}

/// 훅 커맨드 문자열(spec/03 10.1절):
/// `if [ -x <CLI 경로> ]; then <CLI 경로> hook --agent <하니스> --event <이벤트>; fi`
pub fn hook_command(home: &HomeEnv, harness: Harness, event: &str) -> String {
    let cli = shell::quote(&home.installed_exe().to_string_lossy());
    let agent = shell::quote(harness.as_str());
    let ev = shell::quote(event);
    format!("if [ -x {cli} ]; then {cli} hook --agent {agent} --event {ev}; fi")
}

/// claude `permissions.allow`에 넣는 허용 규칙(`Bash(<CLI 경로> *)`, spec/03 12.2절).
/// 스킬 본문의 실행 줄 `<run>`과 글자 단위로 같다.
pub fn claude_allow_rule(home: &HomeEnv) -> String {
    let run = templates::render_run_command(&home.installed_exe());
    format!("Bash({run} *)")
}

/// codex `~/.codex/rules/ergane.rules`의 허용 규칙 한 줄(spec/03 12.2절).
pub fn codex_allow_rule_line(home: &HomeEnv) -> String {
    let cli_json =
        serde_json::to_string(&home.installed_exe().to_string_lossy()).expect("string serializes");
    format!("prefix_rule(pattern=[{cli_json}], decision=\"allow\")")
}

/// 하니스 하나의 훅·규칙 설치 결과.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HookInstallReport {
    pub hook_file: PathBuf,
    /// 훅 설정 파일이 새로 쓰였거나 바뀌었는가.
    pub hooks_changed: bool,
}

fn current_epoch_ms() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0)
}

pub(super) fn write_if_changed(path: &Path, content: &str) -> Result<bool, CoreError> {
    match std::fs::read(path) {
        Ok(existing) if existing == content.as_bytes() => return Ok(false),
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(CoreError::from(e)),
    }
    atomic_write_preserving(path, content.as_bytes())?;
    Ok(true)
}

fn write_json_object_if_changed(
    path: &Path,
    previous_parsed: Option<&Map<String, Value>>,
    next: &Map<String, Value>,
) -> Result<bool, CoreError> {
    if previous_parsed == Some(next) {
        return Ok(false);
    }
    let encoded = serde_json::to_string_pretty(&Value::Object(next.clone()))?;
    write_if_changed(path, &encoded)
}

type JsonObject = Map<String, Value>;
type ReadJsonObject = (Option<JsonObject>, JsonObject);

/// JSON 설정 파일을 읽는다. 없거나 빈 파일이면 `(None, 빈 객체)`.
/// 깨진 JSON이거나 객체가 아니면 `<파일>.broken.<ms>.bak`을 배타 생성으로 만들어 원본을 보존한 뒤
/// `(None, 빈 객체)`에서 새로 만든다. 백업을 만들지 못하면(이미 있는 이름 포함) `Err`로 돌려
/// 호출한 쪽이 원본을 건드리지 않게 한다.
/// 디렉터리·권한 거부 등 I/O 오류도 그대로 `Err`로 돌려준다.
fn read_or_backup_json_object(
    path: &Path,
    now_ms: Option<u128>,
) -> Result<ReadJsonObject, CoreError> {
    let bytes = match std::fs::read(path) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok((None, Map::new())),
        Err(e) => return Err(CoreError::from(e)),
    };
    if bytes.is_empty() {
        return Ok((None, Map::new()));
    }
    let reason = match serde_json::from_slice::<Value>(&bytes) {
        Ok(Value::Object(map)) => return Ok((Some(map.clone()), map)),
        Ok(_) => "JSON 객체가 아니다".to_owned(),
        Err(e) => e.to_string(),
    };
    let ms = now_ms.unwrap_or_else(current_epoch_ms);
    let mut backup_name = path.file_name().unwrap_or_default().to_os_string();
    backup_name.push(format!(".broken.{ms}.bak"));
    let backup_path = path.with_file_name(backup_name);
    match exclusive_write(&backup_path, &bytes) {
        Ok(true) => {
            tracing::warn!(
                path = %path.display(),
                backup = %backup_path.display(),
                "깨진 JSON 설정을 백업하고 새로 만든다 ({reason})"
            );
            Ok((None, Map::new()))
        }
        Ok(false) => Err(CoreError::failed(format!(
            "깨진 설정 {}의 백업 {}가 이미 있어 원본을 보존하지 못했다",
            path.display(),
            backup_path.display()
        ))
        .with_text(
            "hook.backup-exists",
            [("path", backup_path.display().to_string())],
        )),
        Err(e) => Err(CoreError::failed(format!(
            "깨진 설정 {}을 백업하지 못해 설치를 멈춘다: {e}",
            path.display()
        ))
        .with_text("hook.backup-failed", [("path", path.display().to_string())])),
    }
}

/// 우리 항목 가운데 걷을 것.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Which {
    /// 지금 이름과 옛 이름 모두.
    All,
    /// 옛 이름(AgentBridge)만.
    Old,
}

// ─── claude ───

/// claude 훅 항목의 커맨드가 우리 것(`ergane hook` 또는 옛 이름의 훅)인가.
pub fn is_our_claude_hook_command(cmd: &str) -> bool {
    cmd.contains("ergane hook") || cmd.contains("ergane' hook") || is_old_claude_hook_command(cmd)
}

fn is_old_claude_hook_command(cmd: &str) -> bool {
    names::HOOK_COMMAND_PARTS.iter().any(|p| cmd.contains(p))
}

fn is_our_claude_hook_entry(hook: &Value, which: Which) -> bool {
    hook.as_object()
        .and_then(|ho| ho.get("command"))
        .and_then(Value::as_str)
        .is_some_and(|cmd| match which {
            Which::All => is_our_claude_hook_command(cmd),
            Which::Old => is_old_claude_hook_command(cmd),
        })
}

/// 매처 항목에서 우리 훅만 걸러 낸다. 남은 훅과 매처 속성(`matcher` 등)은 그대로 둔다.
/// 우리 훅이 없으면 항목을 그대로 돌려주고, 우리 훅만 있었으면 `None`(항목 삭제)을 돌려준다.
/// 둘째 값은 항목이 바뀌었는지다.
fn strip_our_claude_hooks_from_matcher(entry: &Value, which: Which) -> (Option<Value>, bool) {
    let Some(hooks) = entry
        .as_object()
        .and_then(|o| o.get("hooks"))
        .and_then(Value::as_array)
    else {
        return (Some(entry.clone()), false);
    };
    let kept: Vec<Value> = hooks
        .iter()
        .filter(|h| !is_our_claude_hook_entry(h, which))
        .cloned()
        .collect();
    if kept.len() == hooks.len() {
        return (Some(entry.clone()), false);
    }
    if kept.is_empty() {
        return (None, true);
    }
    let mut next = entry.clone();
    next.as_object_mut()
        .expect("entry is an object")
        .insert("hooks".into(), Value::Array(kept));
    (Some(next), true)
}

/// 허용 규칙 `Bash(<명령> *)`의 명령(닫는 따옴표를 뗀 것).
fn allow_rule_command(entry: &str) -> Option<&str> {
    let inner = entry.strip_prefix("Bash(")?.strip_suffix(" *)")?;
    Some(inner.strip_suffix('\'').unwrap_or(inner))
}

fn is_our_claude_allow_rule(entry: &str, current_rule: &str) -> bool {
    entry == current_rule
        || allow_rule_command(entry).is_some_and(|c| c.ends_with("/ergane/bin/ergane"))
        || is_old_claude_allow_rule(entry)
}

fn is_old_claude_allow_rule(entry: &str) -> bool {
    allow_rule_command(entry)
        .is_some_and(|c| names::CLI_PATH_ENDS.iter().any(|end| c.ends_with(end)))
}

fn claude_matcher_value(home: &HomeEnv, event: &str) -> Value {
    json!({
        "hooks": [
            {
                "type": "command",
                "command": hook_command(home, Harness::Claude, event),
            }
        ]
    })
}

fn merge_claude_settings(home: &HomeEnv, existing: &Map<String, Value>) -> Map<String, Value> {
    const OUR_EVENTS: &[&str] = &["UserPromptSubmit", "Stop", "StopFailure", "Interrupt"];

    let mut merged = existing.clone();
    let prev_hooks = existing
        .get("hooks")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();

    let mut next_hooks = Map::new();
    for (event, val) in &prev_hooks {
        let others: Vec<Value> = val
            .as_array()
            .map(|arr| {
                arr.iter()
                    .filter_map(|m| strip_our_claude_hooks_from_matcher(m, Which::All).0)
                    .collect()
            })
            .unwrap_or_default();
        let mut list = others;
        if OUR_EVENTS.contains(&event.as_str()) {
            list.push(claude_matcher_value(home, event));
        }
        if !list.is_empty() {
            next_hooks.insert(event.clone(), Value::Array(list));
        }
    }
    for &event in OUR_EVENTS {
        if !next_hooks.contains_key(event) {
            next_hooks.insert(
                event.into(),
                Value::Array(vec![claude_matcher_value(home, event)]),
            );
        }
    }
    merged.insert("hooks".into(), Value::Object(next_hooks));

    // permissions.allow 병합: 옛 우리 규칙은 걷고 현재 규칙 하나만 둔다.
    let current_rule = claude_allow_rule(home);
    let mut permissions = merged
        .get("permissions")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let mut allow: Vec<Value> = permissions
        .get("allow")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter(|v| {
                    v.as_str().is_none_or(|s| {
                        s == current_rule || !is_our_claude_allow_rule(s, &current_rule)
                    })
                })
                .cloned()
                .collect()
        })
        .unwrap_or_default();
    if !allow
        .iter()
        .any(|v| v.as_str() == Some(current_rule.as_str()))
    {
        allow.push(Value::String(current_rule));
    }
    permissions.insert("allow".into(), Value::Array(allow));
    merged.insert("permissions".into(), Value::Object(permissions));

    merged
}

fn install_claude_with_clock(
    home: &HomeEnv,
    now_ms: Option<u128>,
) -> Result<HookInstallReport, CoreError> {
    let settings_file = hook_file_path(home, Harness::Claude);
    if let Some(parent) = settings_file.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let (prev, existing) = read_or_backup_json_object(&settings_file, now_ms)?;
    let merged = merge_claude_settings(home, &existing);
    let hooks_changed = write_json_object_if_changed(&settings_file, prev.as_ref(), &merged)?;
    Ok(HookInstallReport {
        hook_file: settings_file,
        hooks_changed,
    })
}

// ─── codex ───

fn is_managed_entry(v: &Value) -> bool {
    has_flag(v, MANAGED_FLAG) || has_flag(v, names::MANAGED_FLAG)
}

fn has_flag(v: &Value, flag: &str) -> bool {
    v.get(flag).and_then(Value::as_bool) == Some(true)
}

fn codex_entry_value(home: &HomeEnv, event: &str) -> Value {
    json!({
        "hooks": [
            {
                "type": "command",
                "command": hook_command(home, Harness::Codex, event),
            }
        ],
        "_ergane_managed": true,
    })
}

fn merge_codex_hooks(home: &HomeEnv, existing: &Map<String, Value>) -> Map<String, Value> {
    const OUR_EVENTS: &[&str] = &["UserPromptSubmit", "Stop", "Interrupt"];

    let mut merged = existing.clone();
    let prev_hooks = existing
        .get("hooks")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();

    let mut next_hooks = Map::new();
    for (event, val) in &prev_hooks {
        let user_only: Vec<Value> = val
            .as_array()
            .map(|arr| {
                arr.iter()
                    .filter(|e| !is_managed_entry(e))
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();
        if OUR_EVENTS.contains(&event.as_str()) {
            let mut list = user_only;
            list.push(codex_entry_value(home, event));
            next_hooks.insert(event.clone(), Value::Array(list));
        } else if !user_only.is_empty() {
            next_hooks.insert(event.clone(), Value::Array(user_only));
        }
    }
    for &event in OUR_EVENTS {
        if !next_hooks.contains_key(event) {
            next_hooks.insert(
                event.into(),
                Value::Array(vec![codex_entry_value(home, event)]),
            );
        }
    }
    merged.insert("hooks".into(), Value::Object(next_hooks));
    merged
}

// ─── codex config.toml: 줄 단위 TOML 인식 ───

/// `config.toml`의 한 줄. `code_start`는 여러 줄 값 밖에서 시작하는지를 뜻한다.
struct TomlLine<'a> {
    /// 줄바꿈을 뺀 본문.
    text: &'a str,
    /// 파일 안 시작 바이트.
    start: usize,
    /// 줄바꿈까지 포함한 끝 바이트(다음 줄의 시작).
    end: usize,
    code_start: bool,
}

/// 파일을 줄로 나누며 멀티라인 문자열, 배열, 인라인 테이블 안의 줄을 구분한다.
fn scan_toml_lines(raw: &str) -> Vec<TomlLine<'_>> {
    let mut lines = Vec::new();
    let mut open: Option<&'static str> = None;
    let mut depth = 0;
    let mut start = 0;
    for chunk in raw.split_inclusive('\n') {
        let content = chunk.strip_suffix('\n').unwrap_or(chunk);
        let text = content.strip_suffix('\r').unwrap_or(content);
        lines.push(TomlLine {
            text,
            start,
            end: start + chunk.len(),
            code_start: open.is_none() && depth == 0,
        });
        open = advance_toml_line(text, open, &mut depth);
        start += chunk.len();
    }
    lines
}

/// 한 줄을 훑은 뒤 멀티라인 문자열이 열려 있는지(`Some(구분자)`)를 돌려준다.
fn advance_toml_line(
    line: &str,
    open: Option<&'static str>,
    depth: &mut usize,
) -> Option<&'static str> {
    const BASIC_ML: &str = "\"\"\"";
    const LITERAL_ML: &str = "'''";
    let bytes = line.as_bytes();
    let mut open = open;
    let mut i = 0;
    while i < bytes.len() {
        if let Some(delim) = open {
            if delim == BASIC_ML && bytes[i] == b'\\' {
                i += 2;
            } else if bytes[i..].starts_with(delim.as_bytes()) {
                open = None;
                i += 3;
            } else {
                i += 1;
            }
            continue;
        }
        match bytes[i] {
            b'#' => break,
            b'"' if bytes[i..].starts_with(BASIC_ML.as_bytes()) => {
                open = Some(BASIC_ML);
                i += 3;
            }
            b'\'' if bytes[i..].starts_with(LITERAL_ML.as_bytes()) => {
                open = Some(LITERAL_ML);
                i += 3;
            }
            b'"' => {
                i += 1;
                while i < bytes.len() && bytes[i] != b'"' {
                    i += if bytes[i] == b'\\' { 2 } else { 1 };
                }
                i += 1;
            }
            b'\'' => {
                i += 1;
                while i < bytes.len() && bytes[i] != b'\'' {
                    i += 1;
                }
                i += 1;
            }
            b'[' | b'{' => {
                *depth += 1;
                i += 1;
            }
            b']' | b'}' => {
                *depth = depth.saturating_sub(1);
                i += 1;
            }
            _ => i += 1,
        }
    }
    open
}

/// TOML 키(점으로 이은 조각, 따옴표 허용)를 읽고 남은 문자열을 돌려준다.
fn parse_toml_key(s: &str) -> Option<(Vec<String>, &str)> {
    let mut parts = Vec::new();
    let mut rest = s;
    loop {
        rest = rest.trim_start();
        let (part, after) = if let Some(q) = rest.strip_prefix('"') {
            let mut out = String::new();
            let mut chars = q.char_indices();
            loop {
                match chars.next()? {
                    (i, '"') => break (out, &q[i + 1..]),
                    (_, '\\') => out.push(chars.next()?.1),
                    (_, c) => out.push(c),
                }
            }
        } else if let Some(q) = rest.strip_prefix('\'') {
            let end = q.find('\'')?;
            (q[..end].to_owned(), &q[end + 1..])
        } else {
            let end = rest
                .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '-'))
                .unwrap_or(rest.len());
            if end == 0 {
                return None;
            }
            (rest[..end].to_owned(), &rest[end..])
        };
        parts.push(part);
        let after = after.trim_start();
        match after.strip_prefix('.') {
            Some(next) => rest = next,
            None => return Some((parts, after)),
        }
    }
}

/// 절 헤더 줄이면 `(배열 표 여부, 키 조각)`을 돌려준다. 앞뒤 공백·뒤따르는 `#` 주석을 허용한다.
fn parse_toml_header(line: &str) -> Option<(bool, Vec<String>)> {
    let trimmed = line.trim();
    let (is_array, rest) = match trimmed.strip_prefix("[[") {
        Some(r) => (true, r),
        None => (false, trimmed.strip_prefix('[')?),
    };
    let (parts, rest) = parse_toml_key(rest)?;
    let rest = rest.strip_prefix(if is_array { "]]" } else { "]" })?;
    let rest = rest.trim_start();
    (rest.is_empty() || rest.starts_with('#')).then_some((is_array, parts))
}

/// `[features]` 선언과 최상위 `features.키 = …`·`features = …` 정의를 센다.
fn features_table_count(text: &str) -> usize {
    let mut before_first_header = true;
    let mut top_level_features = false;
    let mut tables = 0;
    for line in scan_toml_lines(text) {
        if !line.code_start {
            continue;
        }
        if let Some((is_array, parts)) = parse_toml_header(line.text) {
            before_first_header = false;
            if !is_array && parts == ["features"] {
                tables += 1;
            }
        } else if before_first_header
            && let Some((parts, rest)) = parse_toml_key(line.text)
            && parts.first().is_some_and(|p| p == "features")
            && rest.starts_with('=')
        {
            top_level_features = true;
        }
    }
    tables + usize::from(top_level_features)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum MarkerEdit {
    Install,
    Uninstall(Which),
}

/// 새 BEGIN이 보이면 앞의 짝 없는 BEGIN을 남긴다. 원본에서 짝을 찾아 한 번에 걷는다.
fn strip_codex_markers(text: &str, path: &Path, edit: MarkerEdit) -> Option<String> {
    let lines = scan_toml_lines(text);
    let headers: Vec<_> = lines
        .iter()
        .map(|line| {
            line.code_start
                .then(|| parse_toml_header(line.text))
                .flatten()
        })
        .collect();
    let mut skip = vec![false; lines.len()];
    let mut begin = None;
    let mut kept_managed_features = false;

    for (end, line) in lines.iter().enumerate().filter(|(_, line)| line.code_start) {
        let body = line.text.trim();
        if body == TOML_MARKER_START && edit != MarkerEdit::Uninstall(Which::Old) {
            begin = Some((end, TOML_MARKER_END));
        } else if let Some((_, close)) = names::TOML_MARKERS.iter().find(|(s, _)| body == *s) {
            begin = Some((end, close));
        } else if let Some((start, marker)) = begin
            && body == marker
        {
            begin = None;
            skip[start] = true;
            skip[end] = true;

            let Some(header) = (start + 1..end).find(|&i| headers[i].is_some()) else {
                continue;
            };
            if !headers[header]
                .as_ref()
                .is_some_and(|(array, key)| !array && key == &["features"])
            {
                continue;
            }

            let section_end = (header + 1..lines.len())
                .find(|&i| headers[i].is_some())
                .unwrap_or(lines.len());
            let owned_hook = (header + 1..end.min(section_end))
                .find(|&i| lines[i].code_start && lines[i].text.trim() == "hooks = true");
            let has_user_keys = (header + 1..section_end).any(|i| {
                let line = lines[i].text.trim();
                Some(i) != owned_hook && !line.is_empty() && !line.starts_with('#')
            });
            let keep_table = has_user_keys || lines[header].text.trim() != "[features]";
            skip[header] = !keep_table;
            kept_managed_features |= keep_table;

            // 설치에서 사용자 표로 넘길 때는 이미 활성화된 훅도 함께 남긴다.
            if let Some(hook) = owned_hook
                && (!keep_table || edit != MarkerEdit::Install)
            {
                skip[hook] = true;
            }
        }
    }

    let cleaned: String = lines
        .iter()
        .zip(skip)
        .filter(|(_, skip)| !skip)
        .map(|(line, _)| &text[line.start..line.end])
        .collect();
    if kept_managed_features && features_table_count(&cleaned) > 1 {
        tracing::warn!(
            "Codex 설정에 사용자 키가 든 관리 [features]와 별도 [features]가 함께 있다: {}",
            path.display()
        );
        return None;
    }
    Some(cleaned)
}

fn merge_codex_config_toml(path: &Path) -> Result<bool, CoreError> {
    let raw = match std::fs::read_to_string(path) {
        Ok(s) => s,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(CoreError::from(e)),
    };

    let wrapped = format!("{TOML_MARKER_START}\n[features]\nhooks = true\n{TOML_MARKER_END}");
    let Some(outside) = strip_codex_markers(&raw, path, MarkerEdit::Install) else {
        return Ok(false);
    };

    if features_table_count(&outside) > 0 {
        return write_if_changed(path, &outside);
    }

    // 최상위 키 앞에 테이블을 넣으면 그 키가 [features]에 속하게 된다.
    let first_table = scan_toml_lines(&outside)
        .iter()
        .find(|line| line.code_start && parse_toml_header(line.text).is_some())
        .map_or(outside.len(), |line| line.start);
    let preamble_has_keys = outside[..first_table].lines().any(|line| {
        let line = line.trim();
        !line.is_empty() && !line.starts_with('#')
    });
    let insert_at = if preamble_has_keys { first_table } else { 0 };
    let (before, after) = outside.split_at(insert_at);
    let sep = if before.is_empty() || before.ends_with('\n') {
        ""
    } else {
        "\n"
    };
    let new_content = format!("{before}{sep}{wrapped}\n{after}");

    write_if_changed(path, &new_content)
}

fn remove_toml_marker_block(path: &Path, which: Which) -> Result<bool, CoreError> {
    let raw = match std::fs::read_to_string(path) {
        Ok(s) => s,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(CoreError::from(e)),
    };
    match strip_codex_markers(&raw, path, MarkerEdit::Uninstall(which)) {
        Some(cleaned) => write_if_changed(path, &cleaned),
        None => Ok(false),
    }
}

fn install_codex_rules(home: &HomeEnv) -> Result<bool, CoreError> {
    let rules_file = codex_rules_path(home);
    let content = format!("{}\n", codex_allow_rule_line(home));
    write_if_changed(&rules_file, &content)
}

fn install_codex_with_clock(
    home: &HomeEnv,
    now_ms: Option<u128>,
) -> Result<HookInstallReport, CoreError> {
    let codex_dir = home.codex_dir();
    std::fs::create_dir_all(&codex_dir)?;

    let hooks_file = hook_file_path(home, Harness::Codex);
    let (prev, existing) = read_or_backup_json_object(&hooks_file, now_ms)?;
    let merged = merge_codex_hooks(home, &existing);
    let hooks_changed = write_json_object_if_changed(&hooks_file, prev.as_ref(), &merged)?;

    merge_codex_config_toml(&codex_config_toml_path(home))?;
    install_codex_rules(home)?;

    Ok(HookInstallReport {
        hook_file: hooks_file,
        hooks_changed,
    })
}

// ─── agy ───

fn merge_agy_hooks(home: &HomeEnv, existing: &Map<String, Value>) -> Map<String, Value> {
    let mut merged = existing.clone();
    merged.insert(
        AGY_GROUP.into(),
        json!({
            "enabled": true,
            "PreInvocation": [
                {
                    "type": "command",
                    "command": hook_command(home, Harness::Agy, "PreInvocation"),
                }
            ],
            "Stop": [
                {
                    "type": "command",
                    "command": hook_command(home, Harness::Agy, "Stop"),
                }
            ],
            "_ergane_managed": true,
        }),
    );
    merged
}

fn install_agy_with_clock(
    home: &HomeEnv,
    now_ms: Option<u128>,
) -> Result<HookInstallReport, CoreError> {
    let hooks_file = hook_file_path(home, Harness::Agy);
    if let Some(parent) = hooks_file.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let (prev, existing) = read_or_backup_json_object(&hooks_file, now_ms)?;
    let merged = merge_agy_hooks(home, &existing);
    let hooks_changed = write_json_object_if_changed(&hooks_file, prev.as_ref(), &merged)?;
    Ok(HookInstallReport {
        hook_file: hooks_file,
        hooks_changed,
    })
}

/// 지정한 하니스의 전역 훅과 허용 규칙(claude `permissions.allow`, codex `config.toml`·`ergane.rules`)을 설치한다.
pub fn install_hooks(home: &HomeEnv, harness: Harness) -> Result<HookInstallReport, CoreError> {
    install_hooks_with_clock(home, harness, None)
}

/// 시각을 고정해 훅을 설치한다(깨진 JSON 백업 파일 이름을 고정하는 정답 시험용).
pub fn install_hooks_with_clock(
    home: &HomeEnv,
    harness: Harness,
    now_ms: Option<u128>,
) -> Result<HookInstallReport, CoreError> {
    match harness {
        Harness::Claude => install_claude_with_clock(home, now_ms),
        Harness::Codex => install_codex_with_clock(home, now_ms),
        Harness::Agy => install_agy_with_clock(home, now_ms),
        Harness::Opencode => Ok(HookInstallReport {
            hook_file: hook_file_path(home, harness),
            hooks_changed: opencode::install(home)?,
        }),
        // 설정에서 켜는 일은 `hermes config`를 불러야 해서 `prepare_hermes`가 한다.
        Harness::Hermes => Ok(HookInstallReport {
            hook_file: hook_file_path(home, harness),
            hooks_changed: hermes::write_plugin(home, &home.hermes_dir())?,
        }),
    }
}

// ─── codex 훅 신뢰 확인 ───

fn find_codex_managed_hook_index(
    root: &Map<String, Value>,
    event: &str,
    expected_cmd: &str,
) -> Option<usize> {
    let arr = root
        .get("hooks")
        .and_then(Value::as_object)
        .and_then(|h| h.get(event))
        .and_then(Value::as_array)?;
    arr.iter().position(|entry| {
        is_managed_entry(entry)
            && entry
                .as_object()
                .and_then(|o| o.get("hooks"))
                .and_then(Value::as_array)
                .and_then(|h| h.first())
                .and_then(Value::as_object)
                .and_then(|ho| ho.get("command"))
                .and_then(Value::as_str)
                == Some(expected_cmd)
    })
}

fn parse_hooks_state_header(trimmed_line: &str) -> Option<String> {
    let inner = trimmed_line.strip_prefix('[')?.strip_suffix(']')?.trim();
    let rest = inner.strip_prefix("hooks.state.")?.trim();
    if let Some(quoted) = rest.strip_prefix('"').and_then(|s| s.strip_suffix('"')) {
        // TOML 기본 문자열의 `\"`와 `\\`를 푼다.
        let mut out = String::with_capacity(quoted.len());
        let mut chars = quoted.chars();
        while let Some(c) = chars.next() {
            if c == '\\' {
                if let Some(next) = chars.next() {
                    out.push(next);
                }
            } else {
                out.push(c);
            }
        }
        Some(out)
    } else {
        rest.strip_prefix('\'')
            .and_then(|s| s.strip_suffix('\''))
            .map(str::to_owned)
    }
}

fn trusted_hooks_state_keys(config_toml: &str) -> Vec<String> {
    let mut trusted = Vec::new();
    let mut current_key: Option<String> = None;
    let mut has_hash = false;
    let mut disabled = false;

    let flush = |key: &mut Option<String>,
                 has_hash: &mut bool,
                 disabled: &mut bool,
                 out: &mut Vec<String>| {
        if let Some(k) = key.take()
            && *has_hash
            && !*disabled
        {
            out.push(k);
        }
        *has_hash = false;
        *disabled = false;
    };

    for raw_line in config_toml.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            flush(&mut current_key, &mut has_hash, &mut disabled, &mut trusted);
            current_key = parse_hooks_state_header(line);
            continue;
        }
        if current_key.is_none() {
            continue;
        }
        if let Some((k, v)) = line.split_once('=') {
            let k = k.trim();
            let v = v.split('#').next().unwrap_or(v).trim();
            if k == "trusted_hash" {
                let unquoted = v.trim_matches('"').trim_matches('\'');
                if !unquoted.is_empty() {
                    has_hash = true;
                }
            } else if k == "enabled" && v == "false" {
                disabled = true;
            }
        }
    }
    flush(&mut current_key, &mut has_hash, &mut disabled, &mut trusted);
    trusted
}

/// codex가 현재 설치된 우리 `UserPromptSubmit`·`Stop`·`Interrupt` 훅 셋을 모두 신뢰했는가(research/02 5절, spec/03 5.5절).
pub fn is_codex_hooks_trusted(home: &HomeEnv) -> bool {
    let hooks_file = hook_file_path(home, Harness::Codex);
    let Some(root) = read_json_object_quiet(&hooks_file) else {
        return false;
    };
    let ups_cmd = hook_command(home, Harness::Codex, "UserPromptSubmit");
    let stop_cmd = hook_command(home, Harness::Codex, "Stop");
    let interrupt_cmd = hook_command(home, Harness::Codex, "Interrupt");
    let (Some(ups_idx), Some(stop_idx), Some(interrupt_idx)) = (
        find_codex_managed_hook_index(&root, "UserPromptSubmit", &ups_cmd),
        find_codex_managed_hook_index(&root, "Stop", &stop_cmd),
        find_codex_managed_hook_index(&root, "Interrupt", &interrupt_cmd),
    ) else {
        return false;
    };

    let Ok(toml) = std::fs::read_to_string(codex_config_toml_path(home)) else {
        return false;
    };
    let trusted_keys = trusted_hooks_state_keys(&toml);
    let mut candidate_paths = vec![hooks_file.to_string_lossy().into_owned()];
    if let Ok(canon) = std::fs::canonicalize(&hooks_file) {
        let s = canon.to_string_lossy().into_owned();
        if !candidate_paths.contains(&s) {
            candidate_paths.push(s);
        }
    }

    candidate_paths.iter().any(|p| {
        let ups_key = format!("{p}:user_prompt_submit:{ups_idx}:0");
        let stop_key = format!("{p}:stop:{stop_idx}:0");
        let interrupt_key = format!("{p}:interrupt:{interrupt_idx}:0");
        trusted_keys.contains(&ups_key)
            && trusted_keys.contains(&stop_key)
            && trusted_keys.contains(&interrupt_key)
    })
}

// ─── 옛 흔적 정리 (cleanup_legacy_hooks) ───

fn normalize_lexical(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// 작업 폴더가 홈 자체이거나 하니스 전역 설정 폴더(`~/.codex` 등) 안이면 차단 사유를 돌려준다.
pub fn find_blocked_global_cli_dir(home: &HomeEnv, cwd: &Path) -> Option<String> {
    let home_norm = normalize_lexical(&home.home);
    let target = normalize_lexical(cwd);
    if target == home_norm {
        return Some("~".into());
    }
    if let Ok(rel) = target.strip_prefix(&home_norm)
        && let Some(Component::Normal(first)) = rel.components().next()
        && let Some(first_str) = first.to_str()
        && BLOCKED_HOME_SUBDIRS.contains(&first_str)
    {
        return Some(format!("~/{first_str}"));
    }
    for extra in [&home.codex_home, &home.claude_config_dir]
        .into_iter()
        .flatten()
    {
        let extra_norm = normalize_lexical(extra);
        if target.starts_with(&extra_norm) {
            return Some(extra_norm.to_string_lossy().into_owned());
        }
    }
    None
}

/// 심링크를 따라가지 않고 실제 폴더인가.
pub(crate) fn is_real_dir(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|m| m.is_dir())
}

/// 심링크를 따라가지 않고 실제 일반 파일인가.
pub(crate) fn is_real_file(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|m| m.is_file())
}

fn read_json_object_quiet(path: &Path) -> Option<Map<String, Value>> {
    let bytes = std::fs::read(path).ok()?;
    match serde_json::from_slice::<Value>(&bytes).ok()? {
        Value::Object(map) => Some(map),
        _ => None,
    }
}

fn modify_json_if_changed(
    path: &Path,
    strip: impl FnOnce(&mut Map<String, Value>) -> bool,
) -> Result<bool, CoreError> {
    let Some(mut root) = read_json_object_quiet(path) else {
        return Ok(false);
    };
    if !strip(&mut root) {
        return Ok(false);
    }
    let encoded = serde_json::to_string_pretty(&Value::Object(root))?;
    atomic_write_preserving(path, encoded.as_bytes())?;
    Ok(true)
}

fn remove_if_empty_hooks_json(path: &Path) {
    let Some(root) = read_json_object_quiet(path) else {
        return;
    };
    let empty = root.is_empty()
        || (root.len() == 1
            && root
                .get("hooks")
                .and_then(Value::as_object)
                .is_some_and(Map::is_empty));
    if empty {
        let _ = std::fs::remove_file(path);
    }
}

fn remove_if_blank_file(path: &Path) {
    if let Ok(raw) = std::fs::read_to_string(path)
        && raw.trim().is_empty()
    {
        let _ = std::fs::remove_file(path);
    }
}

/// agy 훅 설정에서 우리 그룹을 걷는다.
fn remove_agy_groups(root: &mut Map<String, Value>, which: Which) -> bool {
    let ours = which == Which::All && root.shift_remove(AGY_GROUP).is_some();
    root.shift_remove(names::AGY_GROUP).is_some() || ours
}

/// 전역 `~/.agents/hooks.json`에 남은 옛 `ergane-memory` 그룹만 걷는다.
pub fn cleanup_global_legacy_hooks(home: &HomeEnv) -> Result<Option<PathBuf>, CoreError> {
    let global_agents = home.agents_dir().join("hooks.json");
    let changed =
        modify_json_if_changed(&global_agents, |root| remove_agy_groups(root, Which::All))?;
    Ok(changed.then_some(global_agents))
}

/// 구버전이 프로젝트 폴더(`.codex/`, `.agents/`)와 `~/.agents/hooks.json`에 남긴 우리 항목을 걷는다(spec/03 10.2절).
/// 남의 항목은 보존하고, 우리 항목을 뺀 뒤 비어 버린 프로젝트 파일·폴더 껍데기는 지운다.
pub fn cleanup_legacy_hooks(home: &HomeEnv, cwd: &Path) -> Result<Vec<PathBuf>, CoreError> {
    if let Some(blocked) = find_blocked_global_cli_dir(home, cwd) {
        return Err(CoreError::invalid(format!(
            "cleanupLegacyHooks: refusing to touch {blocked} — CLI global config directory."
        )));
    }

    let mut cleaned = Vec::new();

    // 관리 범위의 폴더(`.codex`·`.agents`)와 파일은 symlink_metadata로 확인한다.
    // 심링크면 따라가지 않고 링크 자체도 건드리지 않는다. 확인된 실제 폴더·파일만 고친다.
    let codex_dir = cwd.join(".codex");
    let agents_dir = cwd.join(".agents");
    let codex_dir_ok = is_real_dir(&codex_dir);
    let agents_dir_ok = is_real_dir(&agents_dir);

    // 1. 프로젝트 `.codex/hooks.json`: `_ergane_managed: true` 항목만 제거.
    let project_codex_hooks = codex_dir.join("hooks.json");
    if codex_dir_ok
        && is_real_file(&project_codex_hooks)
        && modify_json_if_changed(&project_codex_hooks, |root| {
            let Some(hooks) = root.get("hooks").and_then(Value::as_object).cloned() else {
                return false;
            };
            let mut changed = false;
            let mut next_hooks = Map::new();
            for (event, val) in hooks {
                if let Some(arr) = val.as_array() {
                    let kept: Vec<Value> = arr
                        .iter()
                        .filter(|e| !is_managed_entry(e))
                        .cloned()
                        .collect();
                    if kept.len() != arr.len() {
                        changed = true;
                    }
                    if !kept.is_empty() {
                        next_hooks.insert(event, Value::Array(kept));
                    }
                } else {
                    next_hooks.insert(event, val);
                }
            }
            if changed {
                root.insert("hooks".into(), Value::Object(next_hooks));
            }
            changed
        })?
    {
        cleaned.push(project_codex_hooks.clone());
    }

    // 2. 프로젝트 `.agents/hooks.json` + 전역 `~/.agents/hooks.json`: `ergane-memory` 그룹 제거.
    let project_agents_hooks = agents_dir.join("hooks.json");
    if agents_dir_ok
        && is_real_file(&project_agents_hooks)
        && modify_json_if_changed(&project_agents_hooks, |root| {
            remove_agy_groups(root, Which::All)
        })?
    {
        cleaned.push(project_agents_hooks.clone());
    }
    if let Some(global_agents) = cleanup_global_legacy_hooks(home)? {
        cleaned.push(global_agents);
    }

    // 3. 프로젝트 `.codex/config.toml`: 마커 블록 제거.
    let project_codex_toml = codex_dir.join("config.toml");
    if codex_dir_ok
        && is_real_file(&project_codex_toml)
        && remove_toml_marker_block(&project_codex_toml, Which::All)?
    {
        cleaned.push(project_codex_toml.clone());
    }

    // 4. 비어 버린 프로젝트 파일·폴더 껍데기 정리.
    if codex_dir_ok {
        if is_real_file(&project_codex_hooks) {
            remove_if_empty_hooks_json(&project_codex_hooks);
        }
        if is_real_file(&project_codex_toml) {
            remove_if_blank_file(&project_codex_toml);
        }
        let _ = std::fs::remove_dir(&codex_dir);
    }
    if agents_dir_ok {
        if is_real_file(&project_agents_hooks) {
            remove_if_empty_hooks_json(&project_agents_hooks);
        }
        let _ = std::fs::remove_dir(&agents_dir);
    }

    Ok(cleaned)
}

// ─── 상태 조회 (install.status) ───

fn claude_event_installed(home: &HomeEnv, hooks: &Map<String, Value>, event: &str) -> bool {
    let expected = hook_command(home, Harness::Claude, event);
    hooks
        .get(event)
        .and_then(Value::as_array)
        .is_some_and(|arr| {
            arr.iter().any(|m| {
                m.as_object()
                    .and_then(|o| o.get("hooks"))
                    .and_then(Value::as_array)
                    .is_some_and(|inner| {
                        inner.iter().any(|h| {
                            h.as_object()
                                .and_then(|ho| ho.get("command"))
                                .and_then(Value::as_str)
                                == Some(expected.as_str())
                        })
                    })
            })
        })
}

pub fn is_hook_installed(home: &HomeEnv, harness: Harness) -> bool {
    if harness == Harness::Opencode {
        return opencode::is_installed(home);
    }
    if harness == Harness::Hermes {
        return hermes::is_installed(home);
    }
    let path = hook_file_path(home, harness);
    let Some(root) = read_json_object_quiet(&path) else {
        return false;
    };
    match harness {
        Harness::Claude => {
            let Some(hooks) = root.get("hooks").and_then(Value::as_object) else {
                return false;
            };
            ["UserPromptSubmit", "Stop", "StopFailure", "Interrupt"]
                .into_iter()
                .all(|ev| claude_event_installed(home, hooks, ev))
        }
        Harness::Codex => {
            let ups = hook_command(home, Harness::Codex, "UserPromptSubmit");
            let stop = hook_command(home, Harness::Codex, "Stop");
            let interrupt = hook_command(home, Harness::Codex, "Interrupt");
            let json_ok = find_codex_managed_hook_index(&root, "UserPromptSubmit", &ups).is_some()
                && find_codex_managed_hook_index(&root, "Stop", &stop).is_some()
                && find_codex_managed_hook_index(&root, "Interrupt", &interrupt).is_some();
            if !json_ok {
                return false;
            }
            std::fs::read_to_string(codex_config_toml_path(home))
                .ok()
                .is_some_and(|toml| features_table_count(&toml) > 0)
        }
        Harness::Agy => {
            let Some(group) = root.get(AGY_GROUP).and_then(Value::as_object) else {
                return false;
            };
            if group.get("enabled").and_then(Value::as_bool) != Some(true) {
                return false;
            }
            let has_cmd = |event: &str| {
                let expected = hook_command(home, Harness::Agy, event);
                group
                    .get(event)
                    .and_then(Value::as_array)
                    .is_some_and(|arr| {
                        arr.iter().any(|h| {
                            h.as_object()
                                .and_then(|ho| ho.get("command"))
                                .and_then(Value::as_str)
                                == Some(expected.as_str())
                        })
                    })
            };
            has_cmd("PreInvocation") && has_cmd("Stop")
        }
        Harness::Opencode | Harness::Hermes => unreachable!("위에서 답했다"),
    }
}

pub fn inspect_hooks(home: &HomeEnv) -> Vec<InstallItem> {
    Harness::ALL
        .into_iter()
        .map(|harness| InstallItem {
            harness,
            path: hook_file_path(home, harness).to_string_lossy().into_owned(),
            installed: is_hook_installed(home, harness),
            version: None,
        })
        .collect()
}

pub fn is_claude_allow_rule_installed(home: &HomeEnv) -> bool {
    let path = hook_file_path(home, Harness::Claude);
    let Some(root) = read_json_object_quiet(&path) else {
        return false;
    };
    let expected = claude_allow_rule(home);
    root.get("permissions")
        .and_then(Value::as_object)
        .and_then(|p| p.get("allow"))
        .and_then(Value::as_array)
        .is_some_and(|arr| arr.iter().any(|v| v.as_str() == Some(expected.as_str())))
}

pub fn is_codex_allow_rule_installed(home: &HomeEnv) -> bool {
    let expected = codex_allow_rule_line(home);
    std::fs::read_to_string(codex_rules_path(home))
        .ok()
        .is_some_and(|raw| raw.lines().any(|l| l.trim() == expected))
}

/// claude `permissions.allow`와 codex `rules/ergane.rules` 설치 상태(spec/02 4.5절, spec/03 12.2절).
pub fn inspect_allow_rules(home: &HomeEnv) -> Vec<InstallItem> {
    vec![
        InstallItem {
            harness: Harness::Claude,
            path: hook_file_path(home, Harness::Claude)
                .to_string_lossy()
                .into_owned(),
            installed: is_claude_allow_rule_installed(home),
            version: None,
        },
        InstallItem {
            harness: Harness::Codex,
            path: codex_rules_path(home).to_string_lossy().into_owned(),
            installed: is_codex_allow_rule_installed(home),
            version: None,
        },
    ]
}

// ─── 제거 (uninstall) ───

fn strip_claude_settings(home: &HomeEnv, root: &mut Map<String, Value>, which: Which) -> bool {
    let mut changed = false;

    if let Some(prev_hooks) = root.get("hooks").and_then(Value::as_object).cloned() {
        let mut hooks_changed = false;
        let mut next_hooks = Map::new();
        for (event, val) in prev_hooks {
            if let Some(arr) = val.as_array() {
                let mut kept: Vec<Value> = Vec::with_capacity(arr.len());
                for m in arr {
                    let (next, entry_changed) = strip_our_claude_hooks_from_matcher(m, which);
                    hooks_changed |= entry_changed;
                    kept.extend(next);
                }
                if !kept.is_empty() {
                    next_hooks.insert(event, Value::Array(kept));
                }
            } else {
                next_hooks.insert(event, val);
            }
        }
        if hooks_changed {
            changed = true;
            if next_hooks.is_empty() {
                root.shift_remove("hooks");
            } else {
                root.insert("hooks".into(), Value::Object(next_hooks));
            }
        }
    }

    let current_rule = claude_allow_rule(home);
    if let Some(mut perms) = root.get("permissions").and_then(Value::as_object).cloned()
        && let Some(arr) = perms.get("allow").and_then(Value::as_array)
    {
        let kept: Vec<Value> = arr
            .iter()
            .filter(|v| {
                v.as_str().is_none_or(|s| match which {
                    Which::All => !is_our_claude_allow_rule(s, &current_rule),
                    Which::Old => !is_old_claude_allow_rule(s),
                })
            })
            .cloned()
            .collect();
        if kept.len() != arr.len() {
            changed = true;
            if kept.is_empty() {
                perms.shift_remove("allow");
            } else {
                perms.insert("allow".into(), Value::Array(kept));
            }
            if perms.is_empty() {
                root.shift_remove("permissions");
            } else {
                root.insert("permissions".into(), Value::Object(perms));
            }
        }
    }

    changed
}

fn strip_codex_hooks_json(root: &mut Map<String, Value>, which: Which) -> bool {
    let Some(prev_hooks) = root.get("hooks").and_then(Value::as_object).cloned() else {
        return false;
    };
    let mut changed = false;
    let mut next_hooks = Map::new();
    for (event, val) in prev_hooks {
        if let Some(arr) = val.as_array() {
            let kept: Vec<Value> = arr
                .iter()
                .filter(|e| match which {
                    Which::All => !is_managed_entry(e),
                    Which::Old => !has_flag(e, names::MANAGED_FLAG),
                })
                .cloned()
                .collect();
            if kept.len() != arr.len() {
                changed = true;
            }
            if !kept.is_empty() {
                next_hooks.insert(event, Value::Array(kept));
            }
        } else {
            next_hooks.insert(event, val);
        }
    }
    if changed {
        if next_hooks.is_empty() {
            root.shift_remove("hooks");
        } else {
            root.insert("hooks".into(), Value::Object(next_hooks));
        }
    }
    changed
}

/// 전역에 깔린 우리 훅·claude 허용 규칙·codex `config.toml` 마커 블록·codex 규칙 파일을 모두 걷는다.
/// 돌려주는 목록은 실제로 고치거나 지운 파일 경로다. 하나를 고치지 못해도 나머지를 걷고, 끝나면 못 고친 것을 `Err`로 알린다.
pub fn uninstall_hooks_and_rules(home: &HomeEnv) -> Result<Vec<PathBuf>, CoreError> {
    let (touched, failures) = remove_hooks_and_rules(home, Which::All);
    if failures.is_empty() {
        Ok(touched)
    } else {
        Err(CoreError::failed(format!(
            "걷지 못한 것이 있다\n- {}",
            failures.join("\n- ")
        )))
    }
}

/// 고치거나 지운 파일과, 고치지 못한 파일(사유를 붙인 줄)을 돌려준다.
pub(super) fn remove_hooks_and_rules(home: &HomeEnv, which: Which) -> (Vec<PathBuf>, Vec<String>) {
    let mut touched = Vec::new();
    let mut failures = Vec::new();
    let mut note = |path: PathBuf, done: Result<bool, CoreError>| match done {
        Ok(true) => touched.push(path),
        Ok(false) => {}
        Err(e) => failures.push(format!("{}: {e}", path.display())),
    };

    let claude = hook_file_path(home, Harness::Claude);
    let done = modify_json_if_changed(&claude, |root| strip_claude_settings(home, root, which));
    note(claude, done);

    let codex_hooks = hook_file_path(home, Harness::Codex);
    let done = modify_json_if_changed(&codex_hooks, |root| strip_codex_hooks_json(root, which));
    note(codex_hooks, done);

    let codex_toml = codex_config_toml_path(home);
    let done = remove_toml_marker_block(&codex_toml, which);
    note(codex_toml, done);

    let rules = codex_rules_path(home);
    let old_rules = rules.with_file_name(names::CODEX_RULES_FILE);
    if which == Which::All {
        let done = remove_rules_file(&rules);
        note(rules, done);
    }
    let done = remove_rules_file(&old_rules);
    note(old_rules, done);

    let agy = hook_file_path(home, Harness::Agy);
    let done = modify_json_if_changed(&agy, |root| remove_agy_groups(root, which));
    note(agy, done);

    // 옛 이름의 판은 opencode와 hermes에 설치한 적이 없다.
    if which == Which::All {
        for removed in [opencode::uninstall(home), hermes::uninstall(home)] {
            match removed {
                Ok(paths) => touched.extend(paths),
                Err(e) => failures.push(e.to_string()),
            }
        }
    }

    match cleanup_global_legacy_hooks(home) {
        Ok(cleaned) => touched.extend(cleaned),
        Err(e) => failures.push(format!("{}: {e}", home.agents_dir().display())),
    }

    (touched, failures)
}

/// codex 규칙 파일을 지운다. 비게 된 `rules/`도 지운다.
fn remove_rules_file(path: &Path) -> Result<bool, CoreError> {
    if !std::fs::symlink_metadata(path).is_ok_and(|m| !m.is_dir()) {
        return Ok(false);
    }
    std::fs::remove_file(path)?;
    if let Some(dir) = path.parent() {
        let _ = std::fs::remove_dir(dir);
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codex_reinstall_recovers_tables_written_inside_the_managed_block() {
        let tmp = tempfile::tempdir().unwrap();
        let home = HomeEnv::isolated(tmp.path());
        let path = codex_config_toml_path(&home);
        std::fs::create_dir_all(home.codex_dir()).unwrap();
        let user_tables = "[tui]\nnotifications = true\n\n[projects.\"/fixed/workspace\"]\ntrust_level = \"trusted\"\n";
        std::fs::write(
            &path,
            format!("# Ergane BEGIN\n[features]\nhooks = true\n{user_tables}# Ergane END\n"),
        )
        .unwrap();

        let expected =
            format!("# Ergane BEGIN\n[features]\nhooks = true\n# Ergane END\n{user_tables}");
        for _ in 0..2 {
            install_hooks(&home, Harness::Codex).unwrap();
            assert_eq!(std::fs::read_to_string(&path).unwrap(), expected);
        }
    }
    #[test]
    fn codex_reinstall_keeps_user_features_and_recovers_tables_without_a_block() {
        let tmp = tempfile::tempdir().unwrap();
        let home = HomeEnv::isolated(tmp.path());
        let path = codex_config_toml_path(&home);
        std::fs::create_dir_all(home.codex_dir()).unwrap();
        let user_features = "[features] # user-owned\nweb_search = true\n";
        let tui = "[tui]\nnotifications = true\n";
        std::fs::write(
            &path,
            format!("{user_features}# Ergane BEGIN\n[features]\nhooks = true\n{tui}# Ergane END\n"),
        )
        .unwrap();

        install_hooks(&home, Harness::Codex).unwrap();
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            format!("{user_features}{tui}")
        );
    }
    #[test]
    fn codex_install_adopts_mixed_features_without_turning_off_hooks() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("config.toml");
        let features = "[features]\nhooks = true\nsuppress_unstable_features_warning = true\n";
        let expected = format!("{features}[tui]\nnotifications = true\n");
        let begin = "# Ergane BEGIN\n";
        let end = "# Ergane END\n";
        let owned = "[features]\nhooks = true\n";
        let user = "suppress_unstable_features_warning = true\n";
        let tui = "[tui]\nnotifications = true\n";
        for input in [
            format!("{begin}{owned}{user}{end}{tui}"),
            format!("{begin}{owned}{end}{user}{tui}"),
        ] {
            std::fs::write(&path, &input).unwrap();
            for _ in 0..2 {
                merge_codex_config_toml(&path).unwrap();
                assert_eq!(std::fs::read_to_string(&path).unwrap(), expected);
            }

            // Uninstall a still-managed table to verify it only strips the owned hook.
            std::fs::write(&path, input).unwrap();
            assert!(remove_toml_marker_block(&path, Which::All).unwrap());
            assert_eq!(
                std::fs::read_to_string(&path).unwrap(),
                format!("[features]\n{user}{tui}")
            );
        }
    }

    #[test]
    fn codex_install_leaves_conflicting_features_tables_untouched() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("config.toml");
        let input = "[features]\nweb_search = true\n# Ergane BEGIN\n[features]\nhooks = true\nsuppress_unstable_features_warning = true\n# Ergane END\n";
        std::fs::write(&path, input).unwrap();

        assert!(!merge_codex_config_toml(&path).unwrap());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), input);
        assert!(!remove_toml_marker_block(&path, Which::All).unwrap());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), input);
    }

    #[test]
    fn codex_preserves_unpaired_markers_between_independent_blocks() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("config.toml");
        let orphan_and_user = "# Ergane BEGIN\n# User comment after the unpaired marker\n";
        let block = "# Ergane BEGIN\n[features]\nhooks = true\n# Ergane END\n";
        let tui = "[tui]\nnotifications = true\n";
        let legacy = "# AgentBridge:start\n[features]\nhooks = true\n# AgentBridge:end\n";
        std::fs::write(&path, format!("{orphan_and_user}{block}{tui}{legacy}")).unwrap();

        merge_codex_config_toml(&path).unwrap();
        let first = std::fs::read_to_string(&path).unwrap();
        merge_codex_config_toml(&path).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), first);

        remove_toml_marker_block(&path, Which::All).unwrap();
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            format!("{orphan_and_user}{tui}")
        );
    }
}
