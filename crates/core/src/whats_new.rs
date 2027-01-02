//! 업데이트 안내(spec/02 2.10절). 제품 · 버전마다 실린 안내 문서를 화면 종류별로 한 번 내준다.
//!
//! 문서는 `crates/core/whats-new/<제품>/<버전>/`(`ko.md`·`en.md`와 그 문서가 쓰는 그림)이고 빌드 때 실린다(build.rs).
//! 제품은 `extension`(VS Code · Antigravity · Cursor) · `desktop`, 버전은 연결의 제품 버전(hello `appVersion`)이다.
//! 판정과 기록을 한 잠금 안에서 해서, 같은 종류의 창이 여럿 붙어도 먼저 부른 창 하나만 문서를 받는다.

use std::collections::BTreeMap;
use std::sync::Mutex;

use crate::error::CoreError;
use crate::fsutil::atomic_write;
use crate::paths::Paths;
use crate::protocol::methods;
use crate::protocol::{App, WhatsNewTakeResult};
use crate::registry::Registry;
use crate::workspace_store;

mod embedded {
    include!(concat!(env!("OUT_DIR"), "/whats_new.rs"));
}

/// 한 버전 폴더의 (파일 이름, 내용).
pub type Files = &'static [(&'static str, &'static [u8])];
/// `<제품>/<버전>` → 그 버전 폴더의 파일.
pub type Docs = [(&'static str, Files)];

static LOCK: Mutex<()> = Mutex::new(());

pub fn register(r: &mut Registry) {
    r.handle::<methods::WhatsNewTake, _, _>(|ctx, p| async move {
        // 제품 버전을 싣지 않은 옛 화면은 판정하지 않는다(spec/03 5.3절).
        let (Some(app), Some(app_version)) = (ctx.conn.app, ctx.conn.app_version.as_deref()) else {
            return Ok(WhatsNewTakeResult::default());
        };
        take(
            ctx.core.paths(),
            app_key(app),
            product(app),
            app_version,
            &p.locale,
            embedded::DOCS,
        )
    });
}

/// 안내 문서의 제품 폴더 이름.
fn product(app: App) -> &'static str {
    match app {
        App::Vscode | App::Antigravity | App::Cursor => "extension",
        App::Desktop => "desktop",
    }
}

fn app_key(app: App) -> &'static str {
    match app {
        App::Vscode => "vscode",
        App::Antigravity => "antigravity",
        App::Cursor => "cursor",
        App::Desktop => "desktop",
    }
}

/// 이 `app`에 보일 안내가 있으면 그 제품 · 버전 문서를 풀어 경로를 주고, 이번 버전을 본 것으로 적는다.
pub fn take(
    paths: &Paths,
    app: &str,
    product: &str,
    app_version: &str,
    locale: &str,
    docs: &Docs,
) -> Result<WhatsNewTakeResult, CoreError> {
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    // 개발 빌드의 `+…`는 떼고 배포 버전으로 문서를 찾는다.
    let version = app_version.split('+').next().unwrap_or(app_version);
    let record_path = paths.whats_new_json();
    let mut record: BTreeMap<String, String> = std::fs::read(&record_path)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default();
    let seen = record.get(app).map(String::as_str);
    if seen == Some(version) {
        return Ok(WhatsNewTakeResult::default());
    }
    // 기록이 없는 화면은 처음 설치로 본다. 세션이 있는 워크스페이스가 있으면 기존 사용자의 업데이트다.
    let show = seen.is_some() || has_sessions(paths);
    let doc = if show {
        pick(docs, &format!("{product}/{version}"), locale)
    } else {
        None
    };
    let mut result = WhatsNewTakeResult::default();
    if let Some((files, name)) = doc {
        let dir = paths.whats_new_version_dir(product, version);
        std::fs::create_dir_all(&dir)?;
        for (file, body) in files {
            atomic_write(&dir.join(file), body)?;
        }
        result = WhatsNewTakeResult {
            version: Some(version.to_owned()),
            path: Some(ergane_platform::path::stored(&dir.join(name))),
        };
    }
    record.insert(app.to_owned(), version.to_owned());
    if let Some(parent) = record_path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    atomic_write(&record_path, &serde_json::to_vec_pretty(&record)?)?;
    Ok(result)
}

/// 표시 언어의 문서, 없으면 영문 문서. 비어 있는 문서는 없는 것으로 본다.
fn pick(docs: &Docs, key: &str, locale: &str) -> Option<(Files, &'static str)> {
    let files = docs.iter().find(|(k, _)| *k == key)?.1;
    let lang = locale.get(..2).unwrap_or(locale).to_ascii_lowercase();
    let usable = |name: String| {
        files
            .iter()
            .find(|(f, body)| *f == name && !String::from_utf8_lossy(body).trim().is_empty())
            .map(|(f, _)| *f)
    };
    let name = usable(format!("{lang}.md")).or_else(|| usable("en.md".to_owned()))?;
    Some((files, name))
}

fn has_sessions(paths: &Paths) -> bool {
    workspace_store::list_workspaces(paths)
        .iter()
        .any(|w| workspace_store::list_sessions(paths, &w.dir_id).is_ok_and(|s| !s.is_empty()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::harness::Harness;
    use crate::paths::HomeEnv;
    use crate::types::SessionKind;
    use crate::workspace_store::{SessionInit, new_doc, write_workspace};
    use std::path::Path;

    const T: &str = "2026-12-19T00:00:00.000Z";

    fn paths(home: &tempfile::TempDir) -> Paths {
        Paths::new(&HomeEnv::isolated(home.path()), false)
    }

    /// 세션이 하나 있는 워크스페이스를 만든다(기존 사용자).
    fn with_session(p: &Paths) {
        let mut doc = new_doc("app-1a2b", "/tmp/app", T);
        let init = SessionInit::new(
            "11111111-1111-4111-8111-111111111111",
            Harness::Claude,
            SessionKind::Cli,
        );
        doc.add_session(&init, T).unwrap();
        write_workspace(p, "app-1a2b", &doc).unwrap();
    }

    static DOCS: &Docs = &[
        ("desktop/0.14.0", &[("en.md", b"# Desktop")]),
        (
            "extension/0.13.0",
            &[
                ("en.md", b"# New"),
                ("ko.md", b"# \xec\x83\x88"),
                ("shot.png", b"png"),
            ],
        ),
    ];

    // 잡는 결함: 기록을 남기지 않아 같은 화면에 매번 뜨거나, 화면 종류를 가리지 않아 한쪽이 본 뒤 다른 쪽에 안 뜬다.
    #[test]
    fn once_per_app_kind() {
        let home = tempfile::tempdir().unwrap();
        let p = paths(&home);
        with_session(&p);
        let first = take(&p, "vscode", "extension", "0.13.0", "ko", DOCS).unwrap();
        let path = first.path.expect("첫 호출은 문서를 준다");
        assert!(path.ends_with("whats-new/extension/0.13.0/ko.md"));
        // 문서가 쓰는 그림도 함께 풀린다.
        assert!(Path::new(&path).with_file_name("shot.png").is_file());
        assert_eq!(
            take(&p, "vscode", "extension", "0.13.0", "ko", DOCS).unwrap(),
            WhatsNewTakeResult::default()
        );
        assert!(
            take(&p, "antigravity", "extension", "0.13.0", "ko", DOCS)
                .unwrap()
                .path
                .is_some()
        );
    }

    // 잡는 결함: 처음 설치한 화면에 안내가 뜨거나, 이 기능 전부터 쓰던 사용자(기록 없음)에게 안 뜬다.
    #[test]
    fn fresh_install_is_not_an_update() {
        let home = tempfile::tempdir().unwrap();
        let p = paths(&home);
        assert_eq!(
            take(&p, "vscode", "extension", "0.13.0", "en", DOCS).unwrap(),
            WhatsNewTakeResult::default()
        );

        let home = tempfile::tempdir().unwrap();
        let p = paths(&home);
        with_session(&p);
        assert!(
            take(&p, "vscode", "extension", "0.13.0", "en", DOCS)
                .unwrap()
                .path
                .is_some()
        );
    }

    // 잡는 결함: 비워 둔 문서가 빈 창으로 뜨거나, 표시 언어 문서가 없을 때 영문으로 넘어가지 않는다.
    #[test]
    fn empty_doc_is_absent_and_english_is_fallback() {
        static EMPTY_KO: &Docs = &[("extension/0.13.0", &[("ko.md", b" \n")])];
        static ONLY_EN: &Docs = &[("desktop/0.13.0", &[("en.md", b"# New")])];
        let home = tempfile::tempdir().unwrap();
        let p = paths(&home);
        with_session(&p);
        assert_eq!(
            take(&p, "vscode", "extension", "0.13.0", "ko", EMPTY_KO).unwrap(),
            WhatsNewTakeResult::default()
        );
        let r = take(&p, "desktop", "desktop", "0.13.0", "ko", ONLY_EN).unwrap();
        assert!(r.path.unwrap().ends_with("en.md"));
    }

    // 잡는 결함: 다른 제품의 같은 번호 문서가 뜨거나, 제품 버전이 아니라 다른 번호로 문서를 고른다.
    #[test]
    fn product_and_its_version_pick_the_doc() {
        let home = tempfile::tempdir().unwrap();
        let p = paths(&home);
        with_session(&p);
        assert_eq!(
            take(&p, "desktop", "desktop", "0.13.0", "en", DOCS).unwrap(),
            WhatsNewTakeResult::default()
        );
        let r = take(&p, "desktop", "desktop", "0.14.0", "en", DOCS).unwrap();
        assert!(r.path.unwrap().ends_with("whats-new/desktop/0.14.0/en.md"));
    }
}
