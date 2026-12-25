//! 앱 저장소(계획 3.3절). `~/Library/Application Support/<번들 식별자>/`(개발 빌드는 `<번들 식별자>.dev`)에 이름마다
//! JSON 파일 하나를 둔다. 파일마다 `version: 1`이고, 깨졌거나 모르는 `version`이거나 파일별 형식(필드 타입)이 틀리면
//! 기본값으로 쓰게 `null`을 돌려주고 그 파일은 `<이름>.broken-<시각>.json`으로 옮겨 둔다(원본을 지우지 않고, 앞 백업을
//! 덮지 않는다). 프런트가 알림을 띄우도록 `app-store:broken` 이벤트 `{ name, file, error }`를 보낸다. 옮기지 못했으면
//! 원본은 그 자리에 그대로 두고 `file`은 `null`, `error`에 사유를 싣는다.
//! 같은 이름의 읽기·격리·쓰기는 한 줄로 선다(격리 중에 들어온 정상 저장을 옮기지 않게).

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use tauri::{AppHandle, Emitter, Manager, Runtime, State, ipc::Invoke};

use crate::error::{AppError, AppResult, IO};

pub const FORMAT_VERSION: u64 = 1;
pub const BROKEN_EVENT: &str = "app-store:broken";
const BUNDLE_ID: &str = "com.h-taek.ergane";

/// 읽은 결과. `Broken`은 깨진 파일이라는 뜻이다(호출자는 기본값을 쓴다). `moved_to`는 옮겨 둔 곳이고,
/// 옮기지 못했으면 원본이 그대로 있고 사유가 `Err`에 있다.
#[derive(Debug, PartialEq)]
pub enum ReadOutcome {
    Missing,
    Value(Value),
    Broken { moved_to: Result<PathBuf, String> },
}

/// 저장 폴더 하나. 관리 상태로 둔다.
pub struct Store {
    root: PathBuf,
    locks: Mutex<HashMap<String, Arc<Mutex<()>>>>,
    /// 마지막 읽기에서 깨진 파일을 옮기지 못한 이름. 원본이 그대로 있으므로 그 이름의 쓰기를 막는다(원본 보존).
    /// 다음 읽기에서 정상으로 읽히거나 옮겨지면 푼다.
    blocked: Mutex<HashSet<String>>,
}

impl Store {
    pub fn new(root: PathBuf) -> Self {
        Self {
            root,
            locks: Mutex::default(),
            blocked: Mutex::default(),
        }
    }

    /// 이름마다 하나인 잠금. 읽기·격리·쓰기가 같은 이름에서는 한 줄로 선다.
    fn lock_for(&self, name: &str) -> Arc<Mutex<()>> {
        Arc::clone(
            self.locks
                .lock()
                .unwrap()
                .entry(name.to_string())
                .or_default(),
        )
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
        self.read_at(name, now_millis())
    }

    fn read_at(&self, name: &str, now_ms: u128) -> AppResult<ReadOutcome> {
        let path = self.path_of(name)?;
        let lock = self.lock_for(name);
        let _guard = lock.lock().unwrap();
        let bytes = match fs::read(&path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                self.set_blocked(name, false);
                return Ok(ReadOutcome::Missing);
            }
            Err(e) => return Err(e.into()),
        };
        let outcome = match serde_json::from_slice::<Value>(&bytes) {
            Ok(value) if is_valid(name, &value) => ReadOutcome::Value(value),
            _ => ReadOutcome::Broken {
                moved_to: self
                    .quarantine(name, &path, now_ms)
                    .map_err(|e| e.to_string()),
            },
        };
        self.set_blocked(
            name,
            matches!(outcome, ReadOutcome::Broken { moved_to: Err(_) }),
        );
        Ok(outcome)
    }

    fn set_blocked(&self, name: &str, blocked: bool) {
        let mut set = self.blocked.lock().unwrap();
        if blocked {
            set.insert(name.to_string());
        } else {
            set.remove(name);
        }
    }

    fn is_blocked(&self, name: &str) -> bool {
        self.blocked.lock().unwrap().contains(name)
    }

    /// 깨진 파일을 `<이름>.broken-<시각>.json`으로 옮긴다. 있는 백업은 덮지 않고(`-1`, `-2`… 를 붙인다), 실패하면 원본은 그대로다.
    fn quarantine(&self, name: &str, path: &Path, now_ms: u128) -> std::io::Result<PathBuf> {
        for attempt in 0.. {
            let suffix = if attempt == 0 {
                String::new()
            } else {
                format!("-{attempt}")
            };
            let dest = self
                .root
                .join(format!("{name}.broken-{now_ms}{suffix}.json"));
            // 하드 링크는 대상이 이미 있으면 실패한다. rename과 달리 앞 백업을 덮어쓸 수 없다.
            match fs::hard_link(path, &dest) {
                Ok(()) => {
                    if let Err(e) = fs::remove_file(path) {
                        let _ = fs::remove_file(&dest);
                        return Err(e);
                    }
                    return Ok(dest);
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e),
            }
        }
        unreachable!()
    }

    /// 같은 폴더의 임시 파일에 다 쓰고 바꿔 넣는다. 쓰다 죽어도 옛 파일은 그대로다.
    pub fn write(&self, name: &str, value: &Value) -> AppResult<()> {
        let path = self.path_of(name)?;
        if !is_valid(name, value) {
            return Err(AppError::invalid(format!(
                "저장할 값은 version이 {FORMAT_VERSION}이고 {name}의 형식에 맞는 객체여야 한다"
            )));
        }
        let lock = self.lock_for(name);
        let _guard = lock.lock().unwrap();
        if self.is_blocked(name) {
            return Err(AppError::new(
                IO,
                format!(
                    "{name}: 깨진 파일을 옮기지 못해 덮어쓰지 않는다. 파일을 고친 뒤 다시 연다"
                ),
            )
            .with_data(json!({ "reason": "quarantine-failed" })));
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

// 파일별 형식. 필드는 모두 없어도 되지만(프런트가 기본값을 채운다) 있으면 타입이 맞아야 하고 null은 안 된다
// (`terminal.shell`만 null을 받는다). 모르는 필드는 둔다.

/// 누락(`default`로 `None`)은 받고 `null`은 거절한다. `Option<T>` 그대로 쓰면 null도 `None`으로 받는다.
fn not_null<'de, D: serde::Deserializer<'de>, T: Deserialize<'de>>(
    deserializer: D,
) -> Result<Option<T>, D::Error> {
    T::deserialize(deserializer).map(Some)
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum LanguageShape {
    Ko,
    En,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
#[allow(dead_code)]
struct AppSettingsShape {
    #[serde(default, deserialize_with = "not_null")]
    language: Option<LanguageShape>,
    #[serde(default, deserialize_with = "not_null")]
    restore_window: Option<bool>,
    #[serde(default, deserialize_with = "not_null")]
    confirm_close: Option<bool>,
    #[serde(default, deserialize_with = "not_null")]
    terminal: Option<TerminalShape>,
    #[serde(default, deserialize_with = "not_null")]
    appearance: Option<AppearanceShape>,
    #[serde(default, deserialize_with = "not_null")]
    muted_notices: Option<Vec<String>>,
    #[serde(default, deserialize_with = "not_null")]
    web_inspector: Option<bool>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
#[allow(dead_code)]
struct TerminalShape {
    /// 명세상 null 허용(기본 셸).
    shell: Option<String>,
    #[serde(default, deserialize_with = "not_null")]
    font_size: Option<f64>,
}

#[derive(Deserialize)]
#[allow(dead_code)]
struct AppearanceShape {
    #[serde(default, deserialize_with = "not_null")]
    snow: Option<bool>,
    #[serde(default, deserialize_with = "not_null")]
    transparency: Option<bool>,
}

#[derive(Deserialize)]
#[allow(dead_code)]
struct WorkspacesShape {
    #[serde(default, deserialize_with = "not_null")]
    workspaces: Option<HashMap<String, WorkspaceShape>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
#[allow(dead_code)]
struct WorkspaceShape {
    #[serde(default, deserialize_with = "not_null")]
    extra_roots: Option<Vec<String>>,
}

/// `site-zoom`: 브라우저 탭의 사이트(호스트)별 배율(퍼센트, spec/02 6.3절).
#[derive(Deserialize)]
#[allow(dead_code)]
struct SiteZoomShape {
    #[serde(default, deserialize_with = "not_null")]
    sites: Option<HashMap<String, f64>>,
}

fn has_shape<T: DeserializeOwned>(value: &Value) -> bool {
    serde_json::from_value::<T>(value.clone()).is_ok()
}

/// 정상 파일인가: 객체이고 `version`이 1이며 파일별 형식이 맞다. `window-state` 등 그 밖의 이름은 `version`만 본다.
fn is_valid(name: &str, value: &Value) -> bool {
    has_known_version(value)
        && match name {
            "app-settings" => has_shape::<AppSettingsShape>(value),
            "workspaces" => has_shape::<WorkspacesShape>(value),
            "site-zoom" => has_shape::<SiteZoomShape>(value),
            _ => true,
        }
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
            let (file, error) = match moved_to {
                Ok(path) => (
                    path.file_name().map(|n| n.to_string_lossy().into_owned()),
                    None,
                ),
                Err(error) => (None, Some(error)),
            };
            if let Some(error) = &error {
                tracing::warn!("깨진 앱 저장소 파일을 옮기지 못했다({name}): {error}");
            }
            let _ = app.emit(
                BROKEN_EVENT,
                json!({ "name": name, "file": file, "error": error }),
            );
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
    use std::os::unix::fs::PermissionsExt;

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

            let ReadOutcome::Broken {
                moved_to: Ok(moved_to),
            } = outcome
            else {
                panic!("{bytes:?}는 깨진 파일로 다뤄져 옮겨져야 한다: {outcome:?}");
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

    // 잡는 결함: version만 1이면 필드 타입이 틀린 파일(손으로 고친 설정 등)도 정상으로 받아 설정 화면이 엉뚱한 값을 읽는다.
    #[test]
    fn wrong_field_types_count_as_broken_even_with_version_one() {
        let cases: [(&str, &str); 8] = [
            ("app-settings", r#"{"version":1,"language":"fr"}"#),
            ("app-settings", r#"{"version":1,"restoreWindow":"yes"}"#),
            (
                "app-settings",
                r#"{"version":1,"terminal":{"fontSize":"13"}}"#,
            ),
            ("app-settings", r#"{"version":1,"terminal":{"shell":5}}"#),
            ("app-settings", r#"{"version":1,"appearance":{"snow":1}}"#),
            ("app-settings", r#"{"version":1,"mutedNotices":[1]}"#),
            ("workspaces", r#"{"version":1,"workspaces":[]}"#),
            (
                "workspaces",
                r#"{"version":1,"workspaces":{"/x":{"extraRoots":"a"}}}"#,
            ),
        ];
        for (name, text) in cases {
            let (dir, store) = store();
            fs::write(dir.path().join(format!("{name}.json")), text).unwrap();

            let outcome = store.read(name).unwrap();

            assert!(
                matches!(outcome, ReadOutcome::Broken { .. }),
                "{text}: {outcome:?}"
            );
        }
        let (dir, store) = store();
        let good = json!({ "version": 1, "language": "ko", "terminal": { "shell": null, "fontSize": 14 }, "extraField": 1 });
        fs::write(dir.path().join("app-settings.json"), good.to_string()).unwrap();
        assert_eq!(
            store.read("app-settings").unwrap(),
            ReadOutcome::Value(good)
        );
    }

    // 잡는 결함: 필드가 null이어도 정상으로 받아(누락과 구분 못 함) 화면이 null을 값으로 읽는다. null은 terminal.shell만 허용한다.
    #[test]
    fn null_is_refused_everywhere_except_terminal_shell() {
        let refused = [
            ("app-settings", json!({ "version": 1, "language": null })),
            (
                "app-settings",
                json!({ "version": 1, "confirmClose": null }),
            ),
            (
                "app-settings",
                json!({ "version": 1, "restoreWindow": null }),
            ),
            ("app-settings", json!({ "version": 1, "terminal": null })),
            (
                "app-settings",
                json!({ "version": 1, "terminal": { "fontSize": null } }),
            ),
            ("app-settings", json!({ "version": 1, "appearance": null })),
            (
                "app-settings",
                json!({ "version": 1, "appearance": { "snow": null } }),
            ),
            (
                "app-settings",
                json!({ "version": 1, "mutedNotices": null }),
            ),
            ("workspaces", json!({ "version": 1, "workspaces": null })),
            (
                "workspaces",
                json!({ "version": 1, "workspaces": { "/x": null } }),
            ),
            (
                "workspaces",
                json!({ "version": 1, "workspaces": { "/x": { "extraRoots": null } } }),
            ),
        ];
        for (name, value) in refused {
            let (dir, store) = store();
            assert_eq!(
                store.write(name, &value).unwrap_err().kind,
                crate::error::INVALID,
                "쓰기 {value}"
            );
            fs::write(dir.path().join(format!("{name}.json")), value.to_string()).unwrap();
            assert!(
                matches!(store.read(name).unwrap(), ReadOutcome::Broken { .. }),
                "읽기 {value}"
            );
        }
        let (_dir, store) = store();
        let allowed = json!({ "version": 1, "terminal": { "shell": null, "fontSize": 13 } });
        store.write("app-settings", &allowed).unwrap();
        assert_eq!(
            store.read("app-settings").unwrap(),
            ReadOutcome::Value(allowed)
        );
        // 누락은 기본값 몫이라 허용한다.
        let missing = json!({ "version": 1 });
        store.write("workspaces", &missing).unwrap();
        assert_eq!(
            store.read("workspaces").unwrap(),
            ReadOutcome::Value(missing)
        );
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

    // 잡는 결함: 같은 시각에 두 번 깨졌을 때 두 번째 격리가 앞 백업을 덮어써 사용자의 원본 하나가 사라진다.
    #[test]
    fn quarantine_never_overwrites_an_earlier_backup() {
        let (dir, store) = store();
        let path = dir.path().join("app-settings.json");

        fs::write(&path, b"first broken").unwrap();
        let first = store.read_at("app-settings", 1000).unwrap();
        fs::write(&path, b"second broken").unwrap();
        let second = store.read_at("app-settings", 1000).unwrap();

        let (ReadOutcome::Broken { moved_to: Ok(a) }, ReadOutcome::Broken { moved_to: Ok(b) }) =
            (first, second)
        else {
            panic!("둘 다 옮겨져야 한다");
        };
        assert_ne!(a, b);
        assert_eq!(fs::read(a).unwrap(), b"first broken");
        assert_eq!(fs::read(b).unwrap(), b"second broken");
    }

    // 잡는 결함: 옮기지 못했는데도 원본을 지우거나 오류로 앱을 막는다. 기본값으로 쓰고 경고만 해야 한다.
    #[test]
    fn failed_quarantine_leaves_the_original_in_place_and_reports_it() {
        let (dir, store) = store();
        let path = dir.path().join("app-settings.json");
        fs::write(&path, b"{ broken").unwrap();
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o500)).unwrap();

        let outcome = store.read("app-settings");

        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700)).unwrap();
        assert!(
            matches!(outcome, Ok(ReadOutcome::Broken { moved_to: Err(_) })),
            "{outcome:?}"
        );
        assert_eq!(fs::read(&path).unwrap(), b"{ broken");
        assert_eq!(files(dir.path()), ["app-settings.json"]);
    }

    // 잡는 결함: 깨진 파일을 옮기지 못했는데 다음 쓰기가 원본을 덮어, 사용자가 고쳐 볼 원본이 사라진다.
    #[test]
    fn write_is_refused_while_a_broken_file_could_not_be_moved() {
        let (dir, store) = store();
        let path = dir.path().join("app-settings.json");
        fs::write(&path, b"{ broken").unwrap();
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o500)).unwrap();
        let _ = store.read("app-settings");
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700)).unwrap();

        let result = store.write(
            "app-settings",
            &json!({ "version": 1, "restoreWindow": true }),
        );

        assert!(result.is_err(), "{result:?}");
        assert_eq!(fs::read(&path).unwrap(), b"{ broken");
    }

    // 가드: 막힌 이름도 파일을 고친 뒤 다시 읽으면 쓸 수 있어야 한다(영원히 막히지 않는다). 막는 코드가 생기기 전에는 이 시험이
    // 실패하지 않으므로 새 막음이 생기면서 같이 확인한다.
    #[test]
    fn writes_resume_once_the_file_is_fixed_and_read_again() {
        let (dir, store) = store();
        let path = dir.path().join("app-settings.json");
        fs::write(&path, b"{ broken").unwrap();
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o500)).unwrap();
        let _ = store.read("app-settings");
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700)).unwrap();
        fs::write(&path, br#"{"version":1,"restoreWindow":false}"#).unwrap();
        assert!(matches!(
            store.read("app-settings"),
            Ok(ReadOutcome::Value(_))
        ));

        let result = store.write(
            "app-settings",
            &json!({ "version": 1, "restoreWindow": true }),
        );

        assert!(result.is_ok(), "{result:?}");
    }

    // 잡는 결함: 쓰기가 실패했을 때 그 파일의 이전 내용이 사라지거나 반쯤 쓴 임시 파일이 남는다.
    #[test]
    fn failed_write_to_an_unwritable_folder_keeps_the_previous_content() {
        let (dir, store) = store();
        let old = json!({ "version": 1, "restoreWindow": false });
        store.write("app-settings", &old).unwrap();
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o500)).unwrap();

        let result = store.write(
            "app-settings",
            &json!({ "version": 1, "restoreWindow": true }),
        );

        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700)).unwrap();
        assert!(result.is_err());
        assert_eq!(store.read("app-settings").unwrap(), ReadOutcome::Value(old));
        assert_eq!(files(dir.path()), ["app-settings.json"]);
    }

    // 잡는 결함: 격리가 한창인 파일에 들어온 정상 저장을 읽기가 깨진 것으로 보고 옮겨 버린다(읽기·격리·쓰기가 한 줄로 서지 않는다).
    #[test]
    fn reads_and_writes_of_one_file_wait_for_each_other_but_other_files_do_not() {
        let (_dir, store) = store();
        let store = Arc::new(store);
        let held = store.lock_for("app-settings");
        let guard = held.lock().unwrap();
        let wait = |work: Box<dyn FnOnce(&Store) + Send>| {
            let (tx, rx) = std::sync::mpsc::channel();
            let store = Arc::clone(&store);
            std::thread::spawn(move || {
                work(&store);
                let _ = tx.send(());
            });
            rx
        };
        let blocked_read = wait(Box::new(|s| {
            let _ = s.read("app-settings");
        }));
        let blocked_write = wait(Box::new(|s| {
            let _ = s.write("app-settings", &json!({ "version": 1 }));
        }));
        let other = wait(Box::new(|s| {
            let _ = s.read("workspaces");
        }));

        let short = std::time::Duration::from_millis(200);
        assert!(
            other
                .recv_timeout(std::time::Duration::from_secs(5))
                .is_ok()
        );
        assert!(blocked_read.recv_timeout(short).is_err());
        assert!(blocked_write.recv_timeout(short).is_err());
        drop(guard);
        assert!(
            blocked_read
                .recv_timeout(std::time::Duration::from_secs(5))
                .is_ok()
        );
        assert!(
            blocked_write
                .recv_timeout(std::time::Duration::from_secs(5))
                .is_ok()
        );
    }
}
