//! 기억 파일 읽기·쓰기·고정, 목차 재생성, 프로필 골격, `workspaces.json`, 읽기 기록(spec/02 3.4·3.6절).
//!
//! 여기 함수는 모두 동기 파일 작업이다. 쓰는 함수는 부르는 쪽이 기억 줄(`Queues::memory`)을 쥔 채 부른다.

use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use super::format::{
    IndexDoc, MemoryFields, parse_memory_file, render_index, render_memory_file, scope_str,
};
use crate::error::CoreError;
use crate::fsutil::atomic_write;
use crate::paths::Paths;
use crate::types::{MemoryEntry, MemoryScope, MemoryType};

/// 전역 프로필 id. 프로필은 늘 하나다.
pub const DEFAULT_PROFILE_ID: &str = "default";

/// 기억이 서는 한 자리: 자리 종류와 그 폴더의 프로필 id(전역은 `default`, 프로젝트는 프로젝트 키).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Side {
    pub scope: MemoryScope,
    pub profile_id: String,
}

impl Side {
    pub fn global() -> Side {
        Side {
            scope: MemoryScope::Global,
            profile_id: DEFAULT_PROFILE_ID.to_owned(),
        }
    }

    pub fn project(key: impl Into<String>) -> Side {
        Side {
            scope: MemoryScope::Project,
            profile_id: key.into(),
        }
    }

    /// `global/profiles/<id>/` 또는 `global/projects/<id>/`.
    pub fn dir(&self, paths: &Paths) -> PathBuf {
        match self.scope {
            MemoryScope::Global => paths.global_dir().join("profiles").join(&self.profile_id),
            MemoryScope::Project => paths.project_dir(&self.profile_id),
        }
    }

    pub fn docs_dir(&self, paths: &Paths) -> PathBuf {
        self.dir(paths).join("docs")
    }

    pub fn index_path(&self, paths: &Paths) -> PathBuf {
        self.dir(paths).join("index.md")
    }

    /// 거절·성공 문구의 자리 이름.
    pub fn label(&self) -> &'static str {
        scope_label(self.scope)
    }
}

pub fn scope_label(scope: MemoryScope) -> &'static str {
    match scope {
        MemoryScope::Global => "전역",
        MemoryScope::Project => "프로젝트",
    }
}

/// 기억 파일 하나를 읽은 것.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemoryRecord {
    pub fields: MemoryFields,
    pub path: PathBuf,
}

impl MemoryRecord {
    pub fn name(&self) -> &str {
        &self.fields.name
    }

    pub fn entry(&self) -> MemoryEntry {
        MemoryEntry {
            name: self.fields.name.clone(),
            description: self.fields.description.clone(),
            memory_type: self.fields.memory_type,
            pinned: self.fields.pinned,
            path: ergane_platform::path::stored(&self.path),
        }
    }
}

impl IndexDoc for MemoryRecord {
    fn name(&self) -> &str {
        &self.fields.name
    }
    fn description(&self) -> &str {
        &self.fields.description
    }
    fn memory_type(&self) -> MemoryType {
        self.fields.memory_type
    }
    fn pinned(&self) -> bool {
        self.fields.pinned
    }
}

fn read_text(path: &Path) -> Option<String> {
    std::fs::read(path)
        .ok()
        .map(|b| String::from_utf8_lossy(&b).into_owned())
}

/// `docs/` 바로 아래의 머리말을 갖춘 `.md`만 기억이다. 이름의 코드 포인트 순.
pub fn read_memories(paths: &Paths, side: &Side) -> Vec<MemoryRecord> {
    let docs = side.docs_dir(paths);
    let Ok(rd) = std::fs::read_dir(&docs) else {
        return vec![];
    };
    let mut out: Vec<MemoryRecord> = rd
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .filter(|e| e.file_name().to_string_lossy().ends_with(".md"))
        .filter_map(|e| {
            let path = e.path();
            let fields = parse_memory_file(&read_text(&path).unwrap_or_default())?;
            Some(MemoryRecord { fields, path })
        })
        .collect();
    out.sort_by(|a, b| a.fields.name.cmp(&b.fields.name));
    out
}

/// 목차를 기억 파일에 맞춘다. 자리 폴더가 없으면 아무것도 만들지 않고 `None`. 내용이 같으면 쓰지 않는다.
pub fn sync_index(paths: &Paths, side: &Side) -> std::io::Result<Option<PathBuf>> {
    if !side.dir(paths).is_dir() {
        return Ok(None);
    }
    let index = side.index_path(paths);
    let next = render_index(&read_memories(paths, side));
    if read_text(&index).as_deref() != Some(next.as_str()) {
        atomic_write(&index, next.as_bytes())?;
    }
    Ok(Some(index))
}

/// 이름으로 기억을 찾는다. 이름은 자리들을 통틀어 하나라 많아야 한 건이다.
pub fn find(paths: &Paths, sides: &[Side], name: &str) -> Option<(Side, MemoryRecord)> {
    sides.iter().find_map(|side| {
        read_memories(paths, side)
            .into_iter()
            .find(|r| r.fields.name == name)
            .map(|r| (side.clone(), r))
    })
}

fn assert_name_free(paths: &Paths, sides: &[Side], name: &str) -> Result<(), CoreError> {
    match find(paths, sides, name) {
        Some((side, _)) => Err(CoreError::invalid(format!(
            "\"{name}\"은(는) 이미 {} 기억에 있다. 고치려면 memory update를 쓴다",
            side.label()
        ))),
        None => Ok(()),
    }
}

/// 프로필 골격(`profile.json`, `docs/`)을 만든다. 자리 폴더가 이미 있으면 그대로 둔다.
/// 임시 폴더에 다 만든 뒤 rename해 반쯤 만든 폴더가 보이지 않게 한다.
fn ensure_profile(paths: &Paths, side: &Side, now: &str) -> std::io::Result<()> {
    let dir = side.dir(paths);
    if std::fs::metadata(&dir).is_ok() {
        return Ok(());
    }
    let root = dir.parent().expect("자리 폴더의 부모");
    std::fs::create_dir_all(root)?;
    let ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let tmp = root.join(format!(
        ".tmp-{}-{}-{ms}",
        side.profile_id,
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(tmp.join("docs"))?;
    let meta = json!({
        "version": 1,
        "name": side.profile_id,
        "summary": "",
        "createdAt": now,
        "updatedAt": now,
    });
    let mut text = serde_json::to_string_pretty(&meta).map_err(std::io::Error::other)?;
    text.push('\n');
    std::fs::write(tmp.join("profile.json"), text)?;
    if std::fs::rename(&tmp, &dir).is_err() {
        let _ = std::fs::remove_dir_all(&tmp);
    }
    Ok(())
}

/// `add`의 입력(검사를 마친 값).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AddInput {
    pub name: String,
    pub description: String,
    pub memory_type: MemoryType,
    pub body: String,
}

/// `update`에서 바꿀 칸(검사를 마친 값).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Patch {
    pub name: Option<String>,
    pub description: Option<String>,
    pub memory_type: Option<MemoryType>,
    pub body: Option<String>,
}

/// 새 기억을 쓰고 목차를 맞춘다. `sides`는 이름 겹침을 볼 모든 자리다(쓰는 자리 포함).
/// 이름 검사를 골격 만들기보다 먼저 해 거절이면 아무것도 만들지 않는다.
pub fn add(
    paths: &Paths,
    side: &Side,
    sides: &[Side],
    input: &AddInput,
    now: &str,
) -> Result<PathBuf, CoreError> {
    assert_name_free(paths, sides, &input.name)?;
    let target = side.docs_dir(paths).join(format!("{}.md", input.name));
    assert_free_file(&target, &input.name)?;
    ensure_profile(paths, side, now)?;
    let text = render_memory_file(&MemoryFields {
        name: input.name.clone(),
        description: input.description.clone(),
        memory_type: input.memory_type,
        pinned: false,
        body: input.body.clone(),
    });
    publish_new(&target, &input.name, text.as_bytes())?;
    sync_index(paths, side)?;
    Ok(target)
}

fn occupied(name: &str) -> CoreError {
    CoreError::invalid(format!(
        "\"{name}.md\" 파일이 이미 있어 쓰지 않았다. 다른 이름을 쓴다"
    ))
}

/// 새 기억 파일 자리가 비어 있는가. 머리말 없는 파일·폴더·심링크도 자리를 차지한 것으로 본다.
fn assert_free_file(target: &Path, name: &str) -> Result<(), CoreError> {
    match std::fs::symlink_metadata(target) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.into()),
        Ok(_) => Err(occupied(name)),
    }
}

/// 새 자리에 배타 생성한다. 그사이 누가 만들었으면 거절한다.
fn publish_new(target: &Path, name: &str, bytes: &[u8]) -> Result<(), CoreError> {
    if crate::fsutil::exclusive_write(target, bytes)? {
        Ok(())
    } else {
        Err(occupied(name))
    }
}

/// 준 칸만 바꾼다. 이름을 바꾸면 파일 이름도 바꾸고 고정 표시는 그대로 잇는다. (자리, 새 이름).
pub fn update(
    paths: &Paths,
    sides: &[Side],
    name: &str,
    patch: &Patch,
) -> Result<(Side, String), CoreError> {
    let (side, rec) = find(paths, sides, name).ok_or_else(|| {
        CoreError::not_found(format!("\"{name}\"에 해당하는 기억이 없다"))
            .with_text("memory.not-found", [("name", name.to_string())])
    })?;
    let next = MemoryFields {
        name: patch
            .name
            .clone()
            .unwrap_or_else(|| rec.fields.name.clone()),
        description: patch
            .description
            .clone()
            .unwrap_or_else(|| rec.fields.description.clone()),
        memory_type: patch.memory_type.unwrap_or(rec.fields.memory_type),
        pinned: rec.fields.pinned,
        body: patch
            .body
            .clone()
            .unwrap_or_else(|| rec.fields.body.clone()),
    };
    let text = render_memory_file(&next);
    // 이름을 바꾸지 않으면 읽은 파일을 그 자리에서 고친다(파일 이름이 머리말 이름과 달라도).
    let target = if next.name == rec.fields.name {
        rec.path.clone()
    } else {
        side.docs_dir(paths).join(format!("{}.md", next.name))
    };
    if target == rec.path {
        atomic_write(&target, text.as_bytes())?;
    } else {
        assert_name_free(paths, sides, &next.name)?;
        assert_free_file(&target, &next.name)?;
        publish_new(&target, &next.name, text.as_bytes())?;
        match std::fs::remove_file(&rec.path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
            _ => {}
        }
    }
    sync_index(paths, &side)?;
    Ok((side, next.name))
}

/// 기억을 지우고 목차를 맞춘다. 지운 자리.
pub fn delete(paths: &Paths, sides: &[Side], name: &str) -> Result<Side, CoreError> {
    let (side, rec) = find(paths, sides, name).ok_or_else(|| {
        CoreError::not_found(format!("\"{name}\"에 해당하는 기억이 없다"))
            .with_text("memory.not-found", [("name", name.to_string())])
    })?;
    match std::fs::remove_file(&rec.path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
        _ => {}
    }
    sync_index(paths, &side)?;
    Ok(side)
}

/// 고정 토글. 머리말의 `pinned`만 바꾸고 목차를 맞춘다. 바꿨으면 참.
pub fn set_pinned(paths: &Paths, side: &Side, name: &str, pinned: bool) -> Result<bool, CoreError> {
    let (_, rec) = find(paths, std::slice::from_ref(side), name).ok_or_else(|| {
        CoreError::not_found(format!("\"{name}\"에 해당하는 기억이 없다"))
            .with_text("memory.not-found", [("name", name.to_string())])
    })?;
    let changed = rec.fields.pinned != pinned;
    if changed {
        let next = MemoryFields {
            pinned,
            ..rec.fields
        };
        atomic_write(&rec.path, render_memory_file(&next).as_bytes())?;
    }
    sync_index(paths, side)?;
    Ok(changed)
}

/// `workspaces.json`의 `workspaces` 칸. 깨졌거나 모양이 다르면 빈 목록.
fn parse_workspaces(raw: &str) -> Vec<String> {
    let Ok(v) = serde_json::from_str::<Value>(raw) else {
        return vec![];
    };
    v.get("workspaces")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

/// 프로젝트 기억 폴더의 `workspaces.json`에 저장소 경로를 더하고 디스크에 없는 경로를 뺀다. 목록이 바뀌었을 때만 쓴다.
/// 썼으면 참.
pub fn record_project_workspace(
    paths: &Paths,
    project_id: &str,
    workspace_path: &str,
) -> std::io::Result<bool> {
    let file = paths.project_workspaces_json(project_id);
    let raw = read_text(&file).unwrap_or_default();
    let before = parse_workspaces(&raw);
    let mut next: Vec<String> = before
        .iter()
        .filter(|p| Path::new(p).exists())
        .cloned()
        .collect();
    if !next.iter().any(|p| p == workspace_path) {
        next.push(workspace_path.to_owned());
    }
    if !raw.is_empty() && next == before {
        return Ok(false);
    }
    let mut text = serde_json::to_string_pretty(&json!({ "workspaces": next }))
        .map_err(std::io::Error::other)?;
    text.push('\n');
    atomic_write(&file, text.as_bytes())?;
    Ok(true)
}

/// `memory read` 기록: `global/memory-reads.jsonl`에 `{id, scope, at}` 한 줄. 못 써도 읽기는 성립한다.
pub fn append_read_log(paths: &Paths, name: &str, scope: MemoryScope, at: &str) {
    use std::io::Write;
    let line = format!(
        "{}\n",
        json!({ "id": name, "scope": scope_str(scope), "at": at })
    );
    let file = paths.memory_reads_jsonl();
    let r = std::fs::create_dir_all(paths.global_dir()).and_then(|()| {
        std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&file)?
            .write_all(line.as_bytes())
    });
    if let Err(e) = r {
        tracing::warn!("memory: 읽기 기록을 남기지 못했다: {e}");
    }
}
