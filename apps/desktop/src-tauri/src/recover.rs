//! 메인 화면 되살리기. 메인 웹뷰의 웹 프로세스가 죽으면 화면이 통째로 사라지고 빈 창과 브라우저 탭 웹뷰만 남는다. 문서를 다시
//! 불러와 '창 다시 로드'와 같은 길로 되살린다: 창 상태는 앱 저장소에서, 세션은 core에서 되찾고, 앞 문서의 웹뷰 · 스트림 · 커널은 페이지
//! 로드 훅이 정리한다. 저장하기 전의 편집기 수정(마지막 1초)과 저장이 멈춘 수정은 웹 프로세스와 함께 사라진다.
//!
//! 되살린 화면이 곧바로 다시 죽기를 되풀이하면 멈추고 사용자에게 묻는다.

use std::collections::VecDeque;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use tauri::{AppHandle, Manager, Runtime, Webview};
use tauri_plugin_dialog::{
    DialogExt, MessageDialogButtons, MessageDialogKind, MessageDialogResult,
};

use crate::app_store::{ReadOutcome, Store};
use crate::browser;
use crate::error::AppResult;
use crate::windows;

const MAIN: &str = "main";
/// 이 시간 안에 `LIMIT`번까지만 스스로 다시 불러온다.
const WINDOW: Duration = Duration::from_secs(5 * 60);
const LIMIT: usize = 3;

/// 스스로 다시 불러온 때.
#[derive(Default)]
pub struct Recover(Mutex<VecDeque<Instant>>);

impl Recover {
    /// 지금 스스로 다시 불러와도 되는가. 되면 이번 것을 센다.
    fn allow(&self, now: Instant) -> bool {
        let mut at = self.0.lock().unwrap_or_else(|e| e.into_inner());
        while at.front().is_some_and(|t| now.duration_since(*t) >= WINDOW) {
            at.pop_front();
        }
        if at.len() >= LIMIT {
            return false;
        }
        at.push_back(now);
        true
    }

    fn reset(&self) {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).clear();
    }
}

/// 앱 빌더의 `on_web_content_process_terminate` 훅(`lib.rs`가 건다).
pub fn on_web_content_process_terminate<R: Runtime>(webview: &Webview<R>) {
    // 새 창은 메인 화면과 같은 웹 프로세스로 그린다. 메인 화면을 되살리면 새 창도 다시 열린다(`windows`).
    if webview.label() != MAIN {
        browser::on_web_content_process_terminate(webview);
        return;
    }
    let app = webview.app_handle();
    if app.state::<Recover>().allow(Instant::now()) {
        tracing::error!("메인 화면의 웹 프로세스가 끝났다. 화면을 다시 불러온다");
        reload(app);
    } else {
        tracing::error!("메인 화면의 웹 프로세스가 거듭 끝났다. 사용자에게 묻는다");
        browser::main_document_gone(app);
        windows::close_all(app);
        ask(app);
    }
}

fn reload<R: Runtime>(app: &AppHandle<R>) {
    let Some(webview) = app.get_webview(MAIN) else {
        return;
    };
    if let Err(e) = webview.reload() {
        tracing::error!("메인 화면을 다시 불러오지 못했다: {e}");
    }
}

/// 화면이 없으므로 시스템 대화상자로 묻는다.
fn ask<R: Runtime>(app: &AppHandle<R>) {
    let (message, again, quit) = if korean(app) {
        (
            "화면이 여러 번 종료되었습니다. 실행 중인 세션은 유지됩니다. 앱을 종료하면 세션도 종료됩니다.",
            "창 다시 로드",
            "앱 종료",
        )
    } else {
        (
            "The window crashed several times. Running sessions are still active. Quitting the app ends them.",
            "Reload Window",
            "Quit",
        )
    };
    let handle = app.clone();
    app.dialog()
        .message(message)
        .title("Ergane")
        .kind(MessageDialogKind::Error)
        .buttons(MessageDialogButtons::OkCancelCustom(
            again.into(),
            quit.into(),
        ))
        .show_with_result(move |answer| answered(&handle, answer, quit));
}

/// '앱 종료'를 눌렀을 때만 끝낸다. 단추를 누르지 않고 닫히거나 시스템이 대화상자를 띄우지 못하면 `Cancel`이 온다 — 이때 끝내면 도는
/// 세션을 묻지 않고 끝낸다.
fn answered<R: Runtime>(app: &AppHandle<R>, answer: MessageDialogResult, quit: &str) {
    if matches!(answer, MessageDialogResult::Custom(label) if label == quit) {
        app.exit(0);
    } else {
        app.state::<Recover>().reset();
        reload(app);
    }
}

/// 앱 설정의 표시 언어. 정하지 않았으면 시스템 언어를 따른다(화면의 i18n과 같다).
fn korean<R: Runtime>(app: &AppHandle<R>) -> bool {
    let settings = app
        .try_state::<Store>()
        .and_then(|store| store.read("app-settings").ok());
    if let Some(ReadOutcome::Value(v)) = &settings
        && let Some(language) = v["language"].as_str()
    {
        return language == "ko";
    }
    objc2_foundation::NSLocale::preferredLanguages()
        .firstObject()
        .is_some_and(|l| l.to_string().starts_with("ko"))
}

pub fn init<R: Runtime>(app: &AppHandle<R>) -> AppResult<()> {
    app.manage(Recover::default());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    // 잡는 결함: 되살린 화면이 바로 다시 죽는데 끝없이 다시 불러오거나, 오래전에 되살린 것까지 세어 드물게 죽는 화면을 되살리지 않는다.
    #[test]
    fn it_stops_after_repeated_crashes_and_forgets_old_ones() {
        let r = Recover::default();
        let start = Instant::now();
        let at = |secs: u64| start + Duration::from_secs(secs);
        assert!(r.allow(at(0)) && r.allow(at(10)) && r.allow(at(20)));
        assert!(!r.allow(at(299)));
        assert!(r.allow(at(300)), "첫 번째가 5분을 넘겼다");
        assert!(!r.allow(at(301)));
    }
}
