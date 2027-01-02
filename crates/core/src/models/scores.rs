use std::{io::ErrorKind, path::Path};

use serde_json::{Map, Value, json};
use time::{Date, macros::format_description};

use crate::{
    core::Core,
    error::CoreError,
    fsutil::{atomic_write, local_time},
    harness::Harness,
    protocol::ModelsSetParams,
    types::{ModelScore, ModelTier},
};

const NUMBERS: [&str; 5] = ["coding", "reasoning", "agent", "priceIn", "priceOut"];
const DATE_FORMAT: &[time::format_description::BorrowedFormatItem<'_>] =
    format_description!("[year]-[month]-[day]");

/// 등급은 하니스마다 따로 둔다(`tiers.<하니스>.<모델 id>`). 하니스 없이 `tiers.<모델 id>`로 적힌 옛 등급은
/// 모든 하니스의 기본값으로 읽고, 다음 쓰기 때 하니스마다 펼쳐 적는다.
#[derive(Default)]
pub struct ModelScores {
    models: Map<String, Value>,
    tiers: [Map<String, Value>; Harness::ALL.len()],
    legacy_tiers: Map<String, Value>,
}

fn slot(harness: Harness) -> usize {
    Harness::ALL
        .iter()
        .position(|h| *h == harness)
        .expect("harness in ALL")
}

impl ModelScores {
    pub fn score(&self, id: &str) -> Option<ModelScore> {
        serde_json::from_value(self.models.get(id)?.clone()).ok()
    }

    /// 이 하니스에 `tier`를 준 모델이 있는가.
    pub fn has_tier(&self, harness: Harness, tier: ModelTier) -> bool {
        self.tiers[slot(harness)]
            .keys()
            .chain(self.legacy_tiers.keys())
            .any(|id| self.tier(harness, id) == Some(tier))
    }

    pub fn tier(&self, harness: Harness, id: &str) -> Option<ModelTier> {
        let value = self.tiers[slot(harness)]
            .get(id)
            .or_else(|| self.legacy_tiers.get(id))?;
        serde_json::from_value(value.clone()).ok()
    }
}

pub fn tier_name(tier: ModelTier) -> &'static str {
    match tier {
        ModelTier::Frontier => "frontier",
        ModelTier::Smart => "smart",
        ModelTier::Standard => "standard",
        ModelTier::Light => "light",
        ModelTier::Off => "off",
    }
}

fn control(c: char) -> bool {
    c.is_control() || matches!(c, '\u{2028}' | '\u{2029}')
}

/// 가운데 공백은 받는다. opencode의 로컬 모델은 이름에 공백이 있다.
fn untrimmed(id: &str) -> bool {
    let space = |c: char| c.is_whitespace() || c == '\u{feff}';
    id.starts_with(space) || id.ends_with(space)
}

fn valid_id(id: &str) -> bool {
    !id.is_empty() && !id.chars().any(control) && !untrimmed(id)
}

fn valid_date(value: &str) -> bool {
    value.len() == 10 && Date::parse(value, DATE_FORMAT).is_ok_and(|date| date.year() >= 100)
}

fn finite_nonnegative(n: f64) -> bool {
    n.is_finite() && n >= 0.0
}

fn validate_entry(id: &str, entry: &Value) -> Result<Value, CoreError> {
    let Some(fields) = entry.as_object() else {
        return Err(CoreError::failed(format!("{id}: 항목이 객체가 아니다")));
    };
    for key in fields.keys() {
        if !NUMBERS.contains(&key.as_str()) && key != "note" && key != "checkedAt" {
            return Err(CoreError::failed(format!("{id}: 알 수 없는 칸: {key}")));
        }
    }
    let date = entry["checkedAt"]
        .as_str()
        .filter(|s| valid_date(s))
        .ok_or_else(|| CoreError::failed(format!("{id}.checkedAt: YYYY-MM-DD 형식이 아니다")))?;
    let mut clean = json!({"checkedAt": date});
    for field in NUMBERS {
        if let Some(number) = fields.get(field) {
            if !number.as_f64().is_some_and(finite_nonnegative) {
                return Err(CoreError::failed(format!(
                    "{id}.{field}: 0 이상의 유한한 숫자가 아니다"
                )));
            }
            clean[field] = number.clone();
        }
    }
    if fields.contains_key("priceIn") != fields.contains_key("priceOut") {
        return Err(CoreError::failed(format!(
            "{id}: priceIn과 priceOut은 둘 다 있거나 둘 다 없어야 한다"
        )));
    }
    if let Some(note) = fields.get("note") {
        let Some(text) = note.as_str() else {
            return Err(CoreError::failed(format!("{id}.note: 문자열이 아니다")));
        };
        if text.chars().any(control) {
            return Err(CoreError::failed(format!(
                "{id}.note: 줄바꿈이나 제어 문자를 넣지 않는다"
            )));
        }
        clean["note"] = note.clone();
    }
    Ok(clean)
}

pub async fn read_scores(file: &Path) -> Result<ModelScores, CoreError> {
    let bytes = match tokio::fs::read(file).await {
        Ok(bytes) => bytes,
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(ModelScores::default()),
        Err(err) => return Err(err.into()),
    };
    let raw: Value = serde_json::from_slice(&bytes)?;
    let root = raw
        .as_object()
        .ok_or_else(|| CoreError::failed("최상위가 객체가 아니다"))?;
    for key in root.keys() {
        if key != "models" && key != "tiers" {
            return Err(CoreError::failed(format!("알 수 없는 최상위 칸: {key}")));
        }
    }

    let entries = raw["models"]
        .as_object()
        .ok_or_else(|| CoreError::failed("models가 객체가 아니다"))?;
    let mut models = Map::new();
    for (id, entry) in entries {
        if !valid_id(id) {
            return Err(CoreError::failed(format!(
                "모델 id가 올바르지 않다: {}",
                json!(id)
            )));
        }
        models.insert(id.clone(), validate_entry(id, entry)?);
    }

    let mut scores = ModelScores {
        models,
        ..Default::default()
    };
    if let Some(tiers) = root.get("tiers") {
        let tiers = tiers
            .as_object()
            .ok_or_else(|| CoreError::failed("tiers가 객체가 아니다"))?;
        for (key, value) in tiers {
            match (Harness::parse(key), value.as_object()) {
                (Some(harness), Some(entries)) => {
                    for (id, tier) in entries {
                        check_tier(&format!("tiers.{key}"), id, tier)?;
                    }
                    scores.tiers[slot(harness)] = entries.clone();
                }
                (_, None) => {
                    check_tier("tiers", key, value)?;
                    scores.legacy_tiers.insert(key.clone(), value.clone());
                }
                (None, Some(_)) => {
                    return Err(CoreError::failed(format!(
                        "tiers의 하니스가 올바르지 않다: {}",
                        json!(key)
                    )));
                }
            }
        }
    }
    Ok(scores)
}

fn check_tier(at: &str, id: &str, tier: &Value) -> Result<(), CoreError> {
    if !valid_id(id) {
        return Err(CoreError::failed(format!(
            "{at}의 모델 id가 올바르지 않다: {}",
            json!(id)
        )));
    }
    if serde_json::from_value::<ModelTier>(tier.clone()).is_err() {
        return Err(CoreError::failed(format!(
            "{at}.{id}: 등급은 frontier·smart·standard·light·off 중 하나다"
        )));
    }
    Ok(())
}

fn numbers(patch: &ModelsSetParams) -> [Option<f64>; 5] {
    [
        patch.coding,
        patch.reasoning,
        patch.agent,
        patch.price_in,
        patch.price_out,
    ]
}

fn validate_patch(patch: &ModelsSetParams) -> Result<bool, CoreError> {
    if patch.id.is_empty() || patch.id.starts_with("--") {
        return Err(CoreError::invalid("모델 id가 없다"));
    }
    if patch.id.chars().any(control) {
        return Err(CoreError::invalid(
            "모델 id에 줄바꿈이나 제어 문자를 넣지 않는다",
        ));
    }
    if untrimmed(&patch.id) {
        return Err(CoreError::invalid(
            "모델 id는 공백으로 시작하거나 끝나지 않는다",
        ));
    }
    for (field, value) in NUMBERS.into_iter().zip(numbers(patch)) {
        if value.is_some_and(|n| !finite_nonnegative(n)) {
            return Err(CoreError::invalid(format!(
                "{field}에는 0 이상의 유한한 숫자가 온다"
            )));
        }
    }
    if patch.price_in.is_some() != patch.price_out.is_some() {
        return Err(CoreError::invalid(
            "priceIn과 priceOut은 둘 다 주거나 둘 다 비운다",
        ));
    }
    if patch
        .note
        .as_ref()
        .is_some_and(|note| note.chars().any(control))
    {
        return Err(CoreError::invalid(
            "note에 줄바꿈이나 제어 문자를 넣지 않는다",
        ));
    }
    if patch.harness.is_some() && patch.tier.is_none() {
        return Err(CoreError::invalid("--harness는 --tier와 함께 쓴다"));
    }
    let has_score = numbers(patch).iter().any(Option::is_some) || patch.note.is_some();
    if !has_score && patch.tier.is_none() {
        return Err(CoreError::invalid(
            "적을 값이 하나도 없다 (--coding --reasoning --agent --price --note --tier 중 하나 이상)",
        ));
    }
    Ok(has_score)
}

fn json_number(value: f64) -> Value {
    if value.fract() == 0.0 && value < u64::MAX as f64 {
        json!(value as u64)
    } else {
        json!(value)
    }
}

async fn write(
    file: &Path,
    patch: ModelsSetParams,
    today: &str,
    has_score: bool,
) -> Result<String, CoreError> {
    let ModelScores {
        mut models,
        mut tiers,
        legacy_tiers,
    } = read_scores(file).await.map_err(|err| {
        CoreError::failed(format!(
            "모델표 파일을 읽지 못해 쓰지 않는다: {} ({err})",
            file.display()
        ))
    })?;
    let mut confirmation = patch.id.clone();
    if has_score {
        let record = models.entry(patch.id.clone()).or_insert_with(|| json!({}));
        record["checkedAt"] = json!(today);
        for (field, value) in NUMBERS.into_iter().zip(numbers(&patch)) {
            if let Some(value) = value {
                record[field] = json_number(value);
            }
        }
        if let Some(note) = patch.note {
            if note.is_empty() {
                record
                    .as_object_mut()
                    .expect("validated record")
                    .shift_remove("note");
            } else {
                record["note"] = json!(note);
            }
        }
        confirmation.push_str(&format!(" 기록 (확인 {today})"));
    }
    // 옛 등급(하니스 없음)은 하니스마다 펼친다. 하니스별 등급이 이미 있으면 그쪽이 이긴다.
    for map in &mut tiers {
        for (id, tier) in &legacy_tiers {
            if !map.contains_key(id) {
                map.insert(id.clone(), tier.clone());
            }
        }
    }
    if let Some(tier) = patch.tier {
        match patch.harness {
            Some(harness) => {
                tiers[slot(harness)].insert(patch.id, json!(tier));
                confirmation.push_str(&format!(" 등급 {} ({})", tier_name(tier), harness.as_str()));
            }
            None => {
                for map in &mut tiers {
                    map.insert(patch.id.clone(), json!(tier));
                }
                confirmation.push_str(&format!(" 등급 {}", tier_name(tier)));
            }
        }
    }
    let mut value = json!({"models": models});
    let mut by_harness = Map::new();
    for (harness, map) in Harness::ALL.iter().zip(tiers) {
        if !map.is_empty() {
            by_harness.insert(harness.as_str().to_owned(), Value::Object(map));
        }
    }
    if !by_harness.is_empty() {
        value["tiers"] = Value::Object(by_harness);
    }
    let mut bytes = serde_json::to_vec_pretty(&value)?;
    bytes.push(b'\n');
    atomic_write(file, &bytes)?;
    Ok(confirmation)
}

/// Validates and writes under the core's model-score lane. Returns the CLI confirmation.
pub async fn set(core: &Core, patch: ModelsSetParams) -> Result<String, CoreError> {
    if let Some(reason) = core.readonly_reason() {
        return Err(CoreError::not_allowed(reason));
    }
    let score = validate_patch(&patch)?;
    core.queues()
        .model_scores()
        .run(|| async move {
            let now = time::OffsetDateTime::now_utc().unix_timestamp();
            let today = local_time(now).date().to_string();
            write(&core.paths().model_scores_json(), patch, &today, score).await
        })
        .await?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn writes_typescript_score_file_bytes_and_preserves_dates_on_tier_only() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("model-scores.json");
        let cases: Value =
            serde_json::from_str(include_str!("../../tests/golden/models/score-patches.json"))
                .unwrap();
        for case in cases.as_array().unwrap() {
            let patch = serde_json::from_value(case["patch"].clone()).unwrap();
            let has_score = validate_patch(&patch).unwrap();
            let confirmation = write(&path, patch, case["today"].as_str().unwrap(), has_score)
                .await
                .unwrap();
            assert_eq!(confirmation, case["confirmation"]);
        }
        assert_eq!(
            std::fs::read_to_string(path).unwrap(),
            include_str!("../../tests/golden/models/model-scores.json")
        );
    }

    // 잡는 결함: 하니스 없이 적힌 옛 등급을 읽지 못해 사용자가 정한 등급을 잃거나, 한 하니스의 등급을 고칠 때 다른 하니스의
    // 같은 모델 등급까지 바뀐다.
    #[tokio::test]
    async fn keeps_legacy_tiers_for_every_harness_and_sets_one_harness_alone() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("model-scores.json");
        std::fs::write(&path, r#"{"models":{},"tiers":{"m":"smart","n":"light"}}"#).unwrap();
        let old = read_scores(&path).await.unwrap();
        assert_eq!(old.tier(Harness::Agy, "m"), Some(ModelTier::Smart));
        let patch = serde_json::from_value(json!({"id":"m","tier":"off","harness":"agy"})).unwrap();
        write(&path, patch, "2026-09-08", false).await.unwrap();
        let new = read_scores(&path).await.unwrap();
        assert_eq!(new.tier(Harness::Agy, "m"), Some(ModelTier::Off));
        assert_eq!(new.tier(Harness::Claude, "m"), Some(ModelTier::Smart));
        assert_eq!(new.tier(Harness::Codex, "n"), Some(ModelTier::Light));
        let raw: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert!(
            raw["tiers"].get("m").is_none(),
            "옛 칸은 하니스마다 펼쳐 적는다"
        );
    }

    #[tokio::test]
    async fn refuses_to_overwrite_files_with_unknown_record_fields() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("model-scores.json");
        let raw = r#"{"models":{"m":{"coding":0,"checkedAt":"2026-09-07","unknown":2}}}"#;
        std::fs::write(&path, raw).unwrap();
        let patch = serde_json::from_value(json!({"id":"m","coding":1})).unwrap();
        let result = write(&path, patch, "2026-09-08", true).await;
        assert!(result.unwrap_err().message.contains("알 수 없는 칸"));
        assert_eq!(std::fs::read_to_string(path).unwrap(), raw);
    }
}
