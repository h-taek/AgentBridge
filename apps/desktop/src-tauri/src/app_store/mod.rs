//! 앱 저장소(계획 3.3절). `~/Library/Application Support/<번들 식별자>/`(개발 빌드는 `<번들 식별자>.dev`)에 이름마다
//! JSON 파일 하나를 둔다. 파일마다 `version: 1`이고, 깨졌거나 모르는 `version`이면 기본값으로 쓰게 `null`을 돌려주고
//! 그 파일은 `<이름>.broken-<시각>.json`으로 옮겨 둔다(원본을 지우지 않는다). 옮기면 프런트가 알림을 띄우도록
//! `app-store:broken` 이벤트를 보낸다.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};
use tauri::{AppHandle, Emitter, Manager, Runtime, State, ipc::Invoke};

use crate::error::{AppError, AppResult};

pub const FORMAT_VERSION: u64 = 1;
pub const BROKEN_EVENT: &str = "app-store:broken";
const BUNDLE_ID: &str = "com.h-taek.agentbridge";

/// 읽은 결과. `Broken`은 파일을 `moved_to`로 옮겼다는 뜻이다(호출자는 기본값을 쓴다).
#[derive(Debug, PartialEq)]
pub enum ReadOutcome {
    Missing,
    Value(Value),
    Broken { moved_to: PathBuf },
}

/// 저장 폴더 하나. 관리 상태로 둔다.
pub struct Store {
    root: PathBuf,
}

impl Store {
    pub fn new(root: PathBuf) -> Self {
        Self { root }
    }

    /// 이름은 소문자·숫자·`-`만 허용한다(`app-settings` 같은 파일 이름 줄기). 경로 구분자나 `.`이 들어가면 폴더 밖을 건드릴 수 있다.
    fn path_of(&self, name: &str) -> AppResult<PathBuf> {
        let ok = !name.is_empty()
            && name.len() <= 64
            && !name.starts_with('-')
            && name
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
        if !ok {
            return Err(AppError::invalid(format!(
                "저장소 이름이 올바르지 않다: {name}"
            )));
        }
        Ok(self.root.join(format!("{name}.json")))
    }

    pub fn read(&self, name: &str) -> AppResult<ReadOutcome> {
        let path = self.path_of(name)?;
        let bytes = match fs::read(&path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(ReadOutcome::Missing),
            Err(e) => return Err(e.into()),
        };
        match serde_json::from_slice::<Value>(&bytes) {
            Ok(value) if has_known_version(&value) => Ok(ReadOutcome::Value(value)),
            _ => {
                let moved_to = self
                    .root
                    .join(format!("{name}.broken-{}.json", now_millis()));
                fs::rename(&path, &moved_to)?;
                Ok(ReadOutcome::Broken { moved_to })
            }
        }
    }

    /// 같은 폴더의 임시 파일에 다 쓰고 바꿔 넣는다. 쓰다 죽어도 옛 파일은 그대로다.
    pub fn write(&self, name: &str, value: &Value) -> AppResult<()> {
        let path = self.path_of(name)?;
        if !has_known_version(value) {
            return Err(AppError::invalid(format!(
                "저장할 값은 version이 {FORMAT_VERSION}인 객체여야 한다"
            )));
        }
        fs::create_dir_all(&self.root)?;
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let tmp = self.root.join(format!(
            "{name}.json.tmp-{}-{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let result = (|| -> std::io::Result<()> {
            let mut file = fs::File::create(&tmp)?;
            file.write_all(&serde_json::to_vec_pretty(value)?)?;
            file.sync_all()?;
            fs::rename(&tmp, &path)
        })();
        if let Err(e) = result {
            let _ = fs::remove_file(&tmp);
            return Err(e.into());
        }
        Ok(())
    }
}

fn has_known_version(value: &Value) -> bool {
    value
        .as_object()
        .and_then(|o| o.get("version"))
        .and_then(Value::as_u64)
        == Some(FORMAT_VERSION)
}

fn now_millis() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis())
}

/// 앱 저장소 폴더. 개발 빌드는 식별자에 `.dev`를 붙여 설치본과 따로 쓴다.
pub fn default_root(data_dir: &Path) -> PathBuf {
    let id = if cfg!(debug_assertions) {
        format!("{BUNDLE_ID}.dev")
    } else {
        BUNDLE_ID.to_string()
    };
    data_dir.join(id)
}

#[tauri::command]
async fn app_store_read<R: Runtime>(
    app: AppHandle<R>,
    store: State<'_, Store>,
    name: String,
) -> AppResult<Option<Value>> {
    match store.read(&name)? {
        ReadOutcome::Missing => Ok(None),
        ReadOutcome::Value(value) => Ok(Some(value)),
        ReadOutcome::Broken { moved_to } => {
            let file = moved_to
                .file_name()
                .map(|n| n.to_string_lossy().into_owned());
            let _ = app.emit(BROKEN_EVENT, json!({ "name": name, "file": file }));
            Ok(None)
        }
    }
}

#[tauri::command]
async fn app_store_write(store: State<'_, Store>, name: String, value: Value) -> AppResult<()> {
    store.write(&name, &value)
}

pub fn handler<R: Runtime>() -> impl Fn(Invoke<R>) -> bool + Send + Sync + 'static {
    tauri::generate_handler![app_store_read, app_store_write]
}

pub fn init<R: Runtime>(app: &AppHandle<R>) -> AppResult<()> {
    let data_dir = app
        .path()
        .data_dir()
        .map_err(|e| AppError::new(crate::error::IO, e.to_string()))?;
    app.manage(Store::new(default_root(&data_dir)));
    Ok(())
}

pub fn on_exit<R: Runtime>(_app: &AppHandle<R>) {}

#[cfg(test)]
mod tests {
    use super::*;

    fn store() -> (tempfile::TempDir, Store) {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path().to_path_buf());
        (dir, store)
    }

    fn files(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    // 잡는 결함: 깨진 설정 파일이 앱을 막거나, 기본값으로 덮어쓰며 사용자의 원본을 잃는다.
    #[test]
    fn broken_or_unknown_version_reads_as_default_and_keeps_the_original() {
        let cases: [&[u8]; 6] = [
            b"{ not json",
            b"[]",
            b"\"text\"",
            br#"{"language":"ko"}"#,
            br#"{"version":2,"language":"ko"}"#,
            b"\xff\xfe\x00",
        ];
        for bytes in cases {
            let (dir, store) = store();
            fs::write(dir.path().join("app-settings.json"), bytes).unwrap();

            let outcome = store.read("app-settings").unwrap();

            let ReadOutcome::Broken { moved_to } = outcome else {
                panic!("{bytes:?}는 깨진 파일로 다뤄져야 한다: {outcome:?}");
            };
            let name = moved_to.file_name().unwrap().to_string_lossy().into_owned();
            assert!(
                name.starts_with("app-settings.broken-") && name.ends_with(".json"),
                "{name}"
            );
            assert_eq!(fs::read(&moved_to).unwrap(), bytes);
            assert_eq!(files(dir.path()), [name]);
            assert_eq!(store.read("app-settings").unwrap(), ReadOutcome::Missing);
        }
    }

    // 잡는 결함: 정상 파일을 깨진 것으로 오판해 옮기거나, 쓴 값이 다시 읽히지 않는다.
    #[test]
    fn written_value_reads_back_and_is_left_in_place() {
        let (dir, store) = store();
        let value = json!({ "version": 1, "restoreWindow": true });

        store.write("app-settings", &value).unwrap();

        assert_eq!(
            store.read("app-settings").unwrap(),
            ReadOutcome::Value(value)
        );
        assert_eq!(files(dir.path()), ["app-settings.json"]);
    }

    // 잡는 결함: 바꿔 넣기가 실패했을 때 임시 파일이 남거나, 옛 파일이 반쯤 쓴 내용으로 바뀐다.
    #[test]
    fn failed_write_keeps_the_previous_file_and_leaves_no_temp_file() {
        let (dir, store) = store();
        store
            .write("workspaces", &json!({ "version": 1, "workspaces": {} }))
            .unwrap();

        // version이 없는 값은 쓰지 않는다.
        assert_eq!(
            store
                .write("workspaces", &json!({ "workspaces": { "/x": {} } }))
                .unwrap_err()
                .kind,
            crate::error::INVALID
        );
        // 대상 자리가 폴더라 바꿔 넣기가 실패하는 경우.
        fs::create_dir(dir.path().join("window-state.json")).unwrap();
        assert!(
            store
                .write("window-state", &json!({ "version": 1 }))
                .is_err()
        );

        assert_eq!(
            store.read("workspaces").unwrap(),
            ReadOutcome::Value(json!({ "version": 1, "workspaces": {} }))
        );
        assert_eq!(files(dir.path()), ["window-state.json", "workspaces.json"]);
    }

    // 잡는 결함: 이름에 경로를 실어 저장 폴더 밖 파일을 읽고 쓴다.
    #[test]
    fn names_with_paths_or_odd_characters_are_refused() {
        let (dir, store) = store();
        let outside = dir.path().parent().unwrap().join("escaped.json");
        for name in ["", "../escaped", "a/b", "a.b", "App", "-x", "x y", "a\\b"] {
            let value = json!({ "version": 1 });
            assert_eq!(
                store.write(name, &value).unwrap_err().kind,
                crate::error::INVALID,
                "{name:?}"
            );
            assert_eq!(
                store.read(name).unwrap_err().kind,
                crate::error::INVALID,
                "{name:?}"
            );
        }
        assert!(!outside.exists());
        assert!(files(dir.path()).is_empty());
    }
}
