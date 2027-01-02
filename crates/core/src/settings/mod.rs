//! `~/ergane/settings.json` 읽기·검증·쓰기·감시(spec/03 9절, spec/02 7절).
//!
//! - 파일은 점 구분 키의 평평한 JSON 객체다. 모르는 키는 무시하고, 쓸 때도 그대로 둔다.
//! - JSON으로 읽히지 않으면 모든 키를 기본값으로 쓰고 `settings-invalid` 알림을 낸다. 이때 `set`은 거절한다.
//! - 값이 틀린 키는 그 키만 기본값으로 쓰고 같은 알림을 낸다.

use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use ts_rs::TS;

use crate::core::{Core, NewNotice};
use crate::error::CoreError;
use crate::fsutil::atomic_write;
use crate::harness::Harness;
use crate::protocol::methods;
use crate::protocol::{
    Empty, Event, JsonSchema, NoticeButton, NoticeKind, SettingsGetResult, SettingsMigrateResult,
    Text, notice_action_id,
};
use crate::registry::Registry;
use crate::types::{AssistantDetail, ModelTier};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
pub enum RefinePolicy {
    Active,
    Priority,
    Fixed,
    Off,
}

/// 요약에 쓸 모델(spec/02 3.2절). 등급은 모델표의 것이다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
pub enum RefineModel {
    /// 하니스의 기본 모델.
    Default,
    Smart,
    Standard,
    Light,
}

impl RefineModel {
    pub fn tier(self) -> Option<ModelTier> {
        match self {
            RefineModel::Default => None,
            RefineModel::Smart => Some(ModelTier::Smart),
            RefineModel::Standard => Some(ModelTier::Standard),
            RefineModel::Light => Some(ModelTier::Light),
        }
    }
}

/// 설정 값 전부(기본값을 채운 것).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct SettingsValues {
    #[serde(rename = "refine.policy")]
    pub refine_policy: RefinePolicy,
    #[serde(rename = "refine.priorityOrder")]
    pub refine_priority_order: Vec<Harness>,
    #[serde(rename = "refine.fixedCli")]
    pub refine_fixed_cli: Harness,
    #[serde(rename = "refine.model")]
    pub refine_model: RefineModel,
    #[serde(rename = "turns.assistantDetail")]
    pub turns_assistant_detail: AssistantDetail,
    #[serde(rename = "memory.maxArchiveSnapshots")]
    pub memory_max_archive_snapshots: u32,
    #[serde(rename = "launchArgs.claude")]
    pub launch_args_claude: Vec<String>,
    #[serde(rename = "launchArgs.codex")]
    pub launch_args_codex: Vec<String>,
    #[serde(rename = "launchArgs.agy")]
    pub launch_args_agy: Vec<String>,
    #[serde(rename = "launchArgs.opencode")]
    pub launch_args_opencode: Vec<String>,
    #[serde(rename = "launchArgs.hermes")]
    pub launch_args_hermes: Vec<String>,
    #[serde(rename = "codeGraph.enabled")]
    pub code_graph_enabled: bool,
    #[serde(rename = "experimental.coordinator")]
    pub experimental_coordinator: bool,
}

impl Default for SettingsValues {
    fn default() -> Self {
        SettingsValues {
            refine_policy: RefinePolicy::Active,
            refine_priority_order: vec![
                Harness::Agy,
                Harness::Codex,
                Harness::Claude,
                Harness::Opencode,
                Harness::Hermes,
            ],
            refine_fixed_cli: Harness::Agy,
            refine_model: RefineModel::Light,
            turns_assistant_detail: AssistantDetail::Compact,
            memory_max_archive_snapshots: 15,
            launch_args_claude: vec![],
            launch_args_codex: vec![],
            launch_args_agy: vec![],
            launch_args_opencode: vec![],
            launch_args_hermes: vec![],
            code_graph_enabled: true,
            experimental_coordinator: false,
        }
    }
}

impl SettingsValues {
    pub fn launch_args(&self, harness: Harness) -> &[String] {
        match harness {
            Harness::Claude => &self.launch_args_claude,
            Harness::Codex => &self.launch_args_codex,
            Harness::Agy => &self.launch_args_agy,
            Harness::Opencode => &self.launch_args_opencode,
            Harness::Hermes => &self.launch_args_hermes,
        }
    }
}

/// 바꿀 키만 담은 설정. 모르는 키가 있으면 거절한다.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct SettingsPatch {
    #[serde(
        rename = "refine.policy",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    #[ts(optional)]
    pub refine_policy: Option<RefinePolicy>,
    #[serde(
        rename = "refine.priorityOrder",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    #[ts(optional)]
    pub refine_priority_order: Option<Vec<Harness>>,
    #[serde(
        rename = "refine.fixedCli",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    #[ts(optional)]
    pub refine_fixed_cli: Option<Harness>,
    #[serde(
        rename = "refine.model",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    #[ts(optional)]
    pub refine_model: Option<RefineModel>,
    #[serde(
        rename = "turns.assistantDetail",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    #[ts(optional)]
    pub turns_assistant_detail: Option<AssistantDetail>,
    #[serde(
        rename = "memory.maxArchiveSnapshots",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    #[ts(optional)]
    pub memory_max_archive_snapshots: Option<u32>,
    #[serde(
        rename = "launchArgs.claude",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    #[ts(optional)]
    pub launch_args_claude: Option<Vec<String>>,
    #[serde(
        rename = "launchArgs.codex",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    #[ts(optional)]
    pub launch_args_codex: Option<Vec<String>>,
    #[serde(
        rename = "launchArgs.agy",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    #[ts(optional)]
    pub launch_args_agy: Option<Vec<String>>,
    #[serde(
        rename = "launchArgs.opencode",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    #[ts(optional)]
    pub launch_args_opencode: Option<Vec<String>>,
    #[serde(
        rename = "launchArgs.hermes",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    #[ts(optional)]
    pub launch_args_hermes: Option<Vec<String>>,
    #[serde(
        rename = "codeGraph.enabled",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    #[ts(optional)]
    pub code_graph_enabled: Option<bool>,
    #[serde(
        rename = "experimental.coordinator",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    #[ts(optional)]
    pub experimental_coordinator: Option<bool>,
}

/// 틀린 키와 사유. 파일이 통째로 깨졌으면 `key`가 없다.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct SettingsError {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub key: Option<String>,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub text: Option<Text>,
}

/// 디스크에서 읽은 상태.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Loaded {
    pub values: SettingsValues,
    pub errors: Vec<SettingsError>,
    /// 파일이 JSON 객체로 읽히지 않는다.
    pub broken: bool,
}

const BROKEN_SET_MESSAGE: &str = "설정 파일이 깨져 있다. 파일을 먼저 고친다.";

// ─── 키 정의 ───

struct KeyDef {
    key: &'static str,
    description: &'static str,
    schema: fn() -> Value,
}

const KEYS: &[KeyDef] = &[
    KeyDef {
        key: "refine.policy",
        description: "Which harness runs context refinement: active (the harness that triggered it), priority (refine.priorityOrder), fixed (refine.fixedCli), off.",
        schema: || serde_json::json!({ "type": "string", "enum": ["active", "priority", "fixed", "off"], "default": "active" }),
    },
    KeyDef {
        key: "refine.priorityOrder",
        description: "Harness order for the priority policy. Empty means agy, codex, claude, opencode, hermes.",
        schema: || serde_json::json!({ "type": "array", "items": { "type": "string", "enum": ["claude", "codex", "agy", "opencode", "hermes"] }, "uniqueItems": true, "maxItems": 5, "default": ["agy", "codex", "claude", "opencode", "hermes"] }),
    },
    KeyDef {
        key: "refine.fixedCli",
        description: "Harness for the fixed policy.",
        schema: || serde_json::json!({ "type": "string", "enum": ["claude", "codex", "agy", "opencode", "hermes"], "default": "agy" }),
    },
    KeyDef {
        key: "refine.model",
        description: "Model for context refinement: default (the harness's own default), or a tier from the model table (smart, standard, light). Falls back to default when the harness has no model of that tier.",
        schema: || serde_json::json!({ "type": "string", "enum": ["default", "smart", "standard", "light"], "default": "light" }),
    },
    KeyDef {
        key: "turns.assistantDetail",
        description: "How much of each assistant answer is kept in turn records: full 50,000, compact 5,000, minimal 1,000 characters.",
        schema: || serde_json::json!({ "type": "string", "enum": ["full", "compact", "minimal"], "default": "compact" }),
    },
    KeyDef {
        key: "memory.maxArchiveSnapshots",
        description: "How many previous summary snapshots to keep (5-100). The oldest are deleted first.",
        schema: || serde_json::json!({ "type": "integer", "minimum": 5, "maximum": 100, "default": 15 }),
    },
    KeyDef {
        key: "launchArgs.claude",
        description: "Extra arguments for claude session tabs, one argument per element. Forbidden arguments are dropped.",
        schema: || serde_json::json!({ "type": "array", "items": { "type": "string" }, "default": [] }),
    },
    KeyDef {
        key: "launchArgs.codex",
        description: "Extra arguments for codex session tabs, one argument per element. Forbidden arguments are dropped.",
        schema: || serde_json::json!({ "type": "array", "items": { "type": "string" }, "default": [] }),
    },
    KeyDef {
        key: "launchArgs.agy",
        description: "Extra arguments for agy session tabs, one argument per element. Forbidden arguments are dropped.",
        schema: || serde_json::json!({ "type": "array", "items": { "type": "string" }, "default": [] }),
    },
    KeyDef {
        key: "launchArgs.opencode",
        description: "Extra arguments for opencode session tabs, one argument per element. Forbidden arguments are dropped.",
        schema: || serde_json::json!({ "type": "array", "items": { "type": "string" }, "default": [] }),
    },
    KeyDef {
        key: "launchArgs.hermes",
        description: "Extra arguments for hermes session tabs, one argument per element. Forbidden arguments are dropped.",
        schema: || serde_json::json!({ "type": "array", "items": { "type": "string" }, "default": [] }),
    },
    KeyDef {
        key: "codeGraph.enabled",
        description: "Index the code of open workspaces so agents and the code graph view can follow files, functions and calls.",
        schema: || serde_json::json!({ "type": "boolean", "default": true }),
    },
    KeyDef {
        key: "experimental.coordinator",
        description: "Experimental. Let a session coordinate a project's work through subagents, including orchestrators that start their own, and pin sessions. Skills and instructions change for sessions started afterwards.",
        schema: || serde_json::json!({ "type": "boolean", "default": false }),
    },
];

/// 설정 파일 JSON Schema(`ergane settings-schema`, `settings.schema`).
pub fn schema_json() -> Value {
    let mut props = Map::new();
    for k in KEYS {
        let mut s = (k.schema)();
        if let Some(o) = s.as_object_mut() {
            o.insert("description".into(), k.description.into());
        }
        props.insert(k.key.into(), s);
    }
    serde_json::json!({
        "$schema": "http://json-schema.org/draft-07/schema#",
        "title": "Ergane settings",
        "description": "Ergane core settings (~/ergane/settings.json). Flat object with dotted keys.",
        "type": "object",
        "properties": Value::Object(props),
    })
}

// ─── 읽기·검증 ───

/// 값이 틀린 까닭: 로그의 국문과 화면의 문구.
type Refusal = (String, Text);

fn refusal<const N: usize>(message: &str, code: &str, args: [(&str, String); N]) -> Refusal {
    (message.to_owned(), Text::new(code, args))
}

fn harness_list(v: &Value) -> Result<Vec<Harness>, Refusal> {
    let arr = v
        .as_array()
        .ok_or_else(|| refusal("하니스 배열이어야 한다", "settings.want-harness-list", []))?;
    let mut out = Vec::new();
    for x in arr {
        let h = x.as_str().and_then(Harness::parse).ok_or_else(|| {
            refusal(
                "claude·codex·agy·opencode·hermes만 쓴다",
                "settings.want-harness",
                [],
            )
        })?;
        if out.contains(&h) {
            return Err(refusal(
                &format!("{h}가 두 번 있다"),
                "settings.duplicate-harness",
                [("harness", h.to_string())],
            ));
        }
        out.push(h);
    }
    Ok(out)
}

fn boolean(v: &Value) -> Result<bool, Refusal> {
    v.as_bool()
        .ok_or_else(|| refusal("true나 false다", "settings.want-bool", []))
}

fn string_list(v: &Value) -> Result<Vec<String>, Refusal> {
    let refuse = || refusal("문자열 배열이어야 한다", "settings.want-strings", []);
    let arr = v.as_array().ok_or_else(refuse)?;
    arr.iter()
        .map(|x| x.as_str().map(str::to_owned).ok_or_else(refuse))
        .collect()
}

fn enum_value<T: serde::de::DeserializeOwned>(v: &Value, allowed: &str) -> Result<T, Refusal> {
    serde_json::from_value(v.clone()).map_err(|_| {
        refusal(
            &format!("{allowed} 중 하나다"),
            "settings.want-one-of",
            [("allowed", allowed.replace('·', ", "))],
        )
    })
}

/// 키 하나를 검사해 `values`에 넣는다.
fn apply_key(values: &mut SettingsValues, key: &str, v: &Value) -> Result<(), Refusal> {
    match key {
        "refine.policy" => values.refine_policy = enum_value(v, "active·priority·fixed·off")?,
        "refine.priorityOrder" => values.refine_priority_order = harness_list(v)?,
        "refine.fixedCli" => {
            values.refine_fixed_cli = enum_value(v, "claude·codex·agy·opencode·hermes")?
        }
        "refine.model" => values.refine_model = enum_value(v, "default·smart·standard·light")?,
        "turns.assistantDetail" => {
            values.turns_assistant_detail = enum_value(v, "full·compact·minimal")?
        }
        "memory.maxArchiveSnapshots" => {
            let n = v
                .as_u64()
                .filter(|n| (5..=100).contains(n))
                .ok_or_else(|| {
                    refusal(
                        "5~100 사이 정수다",
                        "settings.want-range",
                        [("min", "5".to_owned()), ("max", "100".to_owned())],
                    )
                })?;
            values.memory_max_archive_snapshots = n as u32;
        }
        "launchArgs.claude" => values.launch_args_claude = string_list(v)?,
        "launchArgs.codex" => values.launch_args_codex = string_list(v)?,
        "launchArgs.agy" => values.launch_args_agy = string_list(v)?,
        "launchArgs.opencode" => values.launch_args_opencode = string_list(v)?,
        "launchArgs.hermes" => values.launch_args_hermes = string_list(v)?,
        "codeGraph.enabled" => values.code_graph_enabled = boolean(v)?,
        "experimental.coordinator" => values.experimental_coordinator = boolean(v)?,
        _ => {}
    }
    Ok(())
}

/// 파일 내용(없으면 `None`)을 읽어 값과 오류를 만든다.
pub fn parse(content: Option<&[u8]>) -> Loaded {
    let Some(bytes) = content else {
        return Loaded::default();
    };
    let obj = match serde_json::from_slice::<Value>(bytes) {
        Ok(Value::Object(o)) => o,
        Ok(_) => return broken("JSON 객체가 아니다"),
        Err(e) => return broken(&e.to_string()),
    };
    let mut values = SettingsValues::default();
    let mut errors = Vec::new();
    for k in KEYS {
        if let Some(v) = obj.get(k.key)
            && let Err((message, text)) = apply_key(&mut values, k.key, v)
        {
            errors.push(SettingsError {
                key: Some(k.key.to_owned()),
                message,
                text: Some(text),
            });
        }
    }
    Loaded {
        values,
        errors,
        broken: false,
    }
}

fn broken(reason: &str) -> Loaded {
    Loaded {
        values: SettingsValues::default(),
        errors: vec![SettingsError {
            key: None,
            message: format!("설정 파일을 JSON으로 읽지 못했다: {reason}"),
            text: Some(Text::new("settings.fix-first", [])),
        }],
        broken: true,
    }
}

fn read_file(path: &Path) -> Result<Option<Vec<u8>>, std::io::Error> {
    match std::fs::read(path) {
        Ok(b) => Ok(Some(b)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

pub fn load(path: &Path) -> Loaded {
    match read_file(path) {
        Ok(c) => parse(c.as_deref()),
        Err(e) => broken(&e.to_string()),
    }
}

fn patch_pairs(patch: &SettingsPatch) -> Result<Map<String, Value>, CoreError> {
    match serde_json::to_value(patch)? {
        Value::Object(o) => Ok(o),
        _ => Err(CoreError::invalid("patch가 객체가 아니다")),
    }
}

/// patch를 검사한다(모양은 타입이 이미 맞췄고, 범위 같은 값 검사만 남는다).
fn validate_patch(patch: &Map<String, Value>) -> Result<(), CoreError> {
    let mut scratch = SettingsValues::default();
    for (k, v) in patch {
        apply_key(&mut scratch, k, v).map_err(|(m, text)| CoreError {
            text: Some(text),
            ..CoreError::invalid(format!("{k}: {m}"))
        })?;
    }
    Ok(())
}

fn render(obj: &Map<String, Value>) -> Vec<u8> {
    let mut s = serde_json::to_vec_pretty(obj).expect("settings serialize");
    s.push(b'\n');
    s
}

// ─── core에 붙이기 ───

fn invalid_notice(core: &Core, loaded: &Loaded) -> Option<NewNotice> {
    if loaded.errors.is_empty() {
        return None;
    }
    let path = core.paths().settings_json();
    let (message, text) = if loaded.broken {
        let m = format!(
            "설정 파일이 깨져 모든 값을 기본값으로 쓴다: {}",
            path.display()
        );
        (
            m,
            Text::new(
                "settings.damaged",
                [("path", ergane_platform::path::stored(&path))],
            ),
        )
    } else {
        let keys: Vec<&str> = loaded
            .errors
            .iter()
            .filter_map(|e| e.key.as_deref())
            .collect();
        let m = format!(
            "설정 값이 틀려 기본값으로 쓴다: {} ({})",
            keys.join(", "),
            path.display()
        );
        (
            m,
            Text::new(
                "settings.invalid-values",
                [
                    ("keys", keys.join(", ")),
                    ("path", ergane_platform::path::stored(&path)),
                ],
            ),
        )
    };
    Some(NewNotice {
        kind: NoticeKind::SettingsInvalid,
        harness: None,
        message,
        text,
        actions: vec![NoticeButton {
            id: notice_action_id::OPEN_FILE.into(),
            label: "파일 열기".into(),
        }],
    })
}

const STANDING_KEY: &str = "settings-invalid";

/// 디스크를 다시 읽어 core 상태에 넣는다. 설정 줄 안에서 돌아, 다른 쓰기와 섞여 옛 내용을 덮지 않는다.
pub async fn reload(core: &Core) {
    let c2 = core.clone();
    if let Err(e) = core
        .queues()
        .settings()
        .run(|| async move { reload_in_lane(&c2) })
        .await
    {
        tracing::error!("설정 다시 읽기 실패: {e}");
    }
}

/// `reload`와 같고, 부른 쪽이 설정 줄을 쥐고 있다. 바뀌었으면 `settings.changed`를 보내고 알림을 맞춘다.
fn reload_in_lane(core: &Core) {
    let loaded = load(&core.paths().settings_json());
    let was = core.settings();
    let changed = core.replace_settings(loaded.clone());
    if changed {
        core.set_standing_notice(STANDING_KEY, invalid_notice(core, &loaded));
        crate::launch_args::sync_dropped_notices(core);
        core.emit_all(Event::SettingsChanged);
        core.graph().settings_changed(core, was.code_graph_enabled);
        // 세션 목록에 고정을 싣는지가 바뀐다(spec/02 2.2절).
        if core.settings().experimental_coordinator != was.experimental_coordinator {
            for ws in crate::workspace_store::list_workspaces(core.paths()) {
                core.session_meta_changed(&ws.workspace_id);
            }
        }
    }
}

/// core가 처음 읽을 때. 알림은 붙는 화면마다 보인다.
pub(crate) fn initial(core: &Core) {
    let loaded = core.settings_loaded();
    core.set_standing_notice(STANDING_KEY, invalid_notice(core, &loaded));
}

async fn set(core: Core, patch: SettingsPatch) -> Result<Empty, CoreError> {
    let pairs = patch_pairs(&patch)?;
    validate_patch(&pairs)?;
    let path = core.paths().settings_json();
    let c2 = core.clone();
    core.queues()
        .settings()
        .run(|| async move {
            let current = read_file(&path)?;
            let mut obj = match current.as_deref() {
                None => Map::new(),
                Some(b) => match serde_json::from_slice::<Value>(b) {
                    Ok(Value::Object(o)) => o,
                    _ => {
                        return Err(CoreError::invalid(BROKEN_SET_MESSAGE)
                            .with_text("settings.fix-first", []));
                    }
                },
            };
            for (k, v) in pairs {
                obj.insert(k, v);
            }
            atomic_write(&path, &render(&obj))?;
            reload_in_lane(&c2);
            Ok(Empty {})
        })
        .await?
}

async fn migrate(core: Core, values: SettingsPatch) -> Result<SettingsMigrateResult, CoreError> {
    let pairs = patch_pairs(&values)?;
    validate_patch(&pairs)?;
    let path = core.paths().settings_json();
    let c2 = core.clone();
    core.queues()
        .settings()
        .run(|| async move {
            // 사용자가 그사이 파일을 만들었으면 덮지 않는다(배타 생성).
            let written = crate::fsutil::exclusive_write(&path, &render(&pairs))?;
            if written {
                reload_in_lane(&c2);
            }
            Ok(SettingsMigrateResult { written })
        })
        .await?
}

/// 파일 감시를 건다. 파일이 아니라 부모 폴더를 보고, 이벤트마다 대상 파일을 다시 읽는다(rename 저장 대비).
pub(crate) fn start_watch(core: &Core) -> Result<notify::RecommendedWatcher, CoreError> {
    use notify::Watcher;
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<()>();
    let tx_again = tx.clone();
    let target = core.paths().settings_json();
    let name = target
        .file_name()
        .map(|n| n.to_os_string())
        .unwrap_or_default();
    let mut watcher = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
        if let Ok(ev) = res
            && ev
                .paths
                .iter()
                .any(|p| p.file_name() == Some(name.as_os_str()))
        {
            let _ = tx.send(());
        }
    })
    .map_err(|e| CoreError::failed(format!("설정 파일 감시를 걸지 못했다: {e}")))?;
    watcher
        .watch(core.paths().root(), notify::RecursiveMode::NonRecursive)
        .map_err(|e| CoreError::failed(format!("설정 파일 감시를 걸지 못했다: {e}")))?;
    // 처음 읽은 뒤 감시를 걸기 전에 바뀐 것을 놓치지 않게 한 번 더 읽는다.
    let _ = tx_again.send(());
    let weak = core.downgrade();
    tokio::spawn(async move {
        while rx.recv().await.is_some() {
            while rx.try_recv().is_ok() {}
            let Some(core) = weak.upgrade() else { break };
            reload(&core).await;
        }
    });
    Ok(watcher)
}

pub fn register(r: &mut Registry) {
    r.handle::<methods::SettingsGet, _, _>(|ctx, _p| async move {
        let l = ctx.core.settings_loaded();
        Ok(SettingsGetResult {
            values: l.values,
            errors: l.errors,
        })
    });
    r.handle::<methods::SettingsSet, _, _>(|ctx, p| set(ctx.core, p.patch));
    r.handle::<methods::SettingsMigrate, _, _>(|ctx, p| migrate(ctx.core, p.values));
    r.handle::<methods::SettingsSchema, _, _>(
        |_ctx, _p| async move { Ok(JsonSchema(schema_json())) },
    );
    // '파일 열기'는 화면이 직접 연다. core는 받기만 한다.
    r.notice_action(
        NoticeKind::SettingsInvalid,
        |_core, _a| async move { Ok(()) },
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    // 잡는 결함: 값 하나가 틀렸을 때 그 키만이 아니라 다른 키까지 기본값으로 돌아가거나, 틀린 값을 그대로 쓴다.
    #[test]
    fn invalid_key_falls_back_alone() {
        let l = parse(Some(
            br#"{"refine.policy":"priority","memory.maxArchiveSnapshots":4,"x.unknown":1}"#,
        ));
        assert!(!l.broken);
        assert_eq!(l.values.refine_policy, RefinePolicy::Priority);
        assert_eq!(l.values.memory_max_archive_snapshots, 15);
        assert_eq!(l.errors.len(), 1);
        assert_eq!(
            l.errors[0].key.as_deref(),
            Some("memory.maxArchiveSnapshots")
        );
    }

    // 잡는 결함: 하니스 순서에 같은 하니스가 둘 있어도 받는다(spec/02 7절 '중복 없음').
    #[test]
    fn priority_order_rejects_duplicates() {
        let l = parse(Some(br#"{"refine.priorityOrder":["codex","codex"]}"#));
        assert_eq!(
            l.values.refine_priority_order,
            SettingsValues::default().refine_priority_order
        );
        assert_eq!(l.errors.len(), 1);
    }
}
