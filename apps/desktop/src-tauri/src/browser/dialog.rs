//! 탭의 페이지가 띄운 대화상자(alert · confirm · prompt). 화면에 물어 답을 페이지에 돌려준다. 상태는 모두 메인 스레드에 둔다.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::{Value, json};
use tauri::plugin::{Plugin, TauriPlugin};
use tauri::{AppHandle, Runtime, ipc::Invoke};

/// 화면에 알리는 일(이벤트 이름, 내용).
type Tell = dyn Fn(&str, Value);
/// 답(받아들임, 적은 글)을 페이지에 돌려주는 일.
pub type Completion = Box<dyn FnOnce(bool, Option<String>)>;

/// 페이지가 띄운 대화상자 하나.
pub struct Dialog {
    pub kind: &'static str,
    pub message: String,
    pub default: Option<String>,
    pub origin: String,
}

struct Pending {
    view: usize,
    completion: Completion,
}

struct View {
    tab: String,
    sink: Rc<Tell>,
}

#[derive(Default)]
struct State {
    views: HashMap<usize, View>,
    pending: HashMap<String, Pending>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
}
static NEXT: AtomicU64 = AtomicU64::new(1);

/// 탭 웹뷰(`view_id`)의 대화상자를 `sink`로 알린다.
pub fn register(view: usize, tab: String, sink: Box<Tell>) {
    STATE.with_borrow_mut(|state| {
        let sink = sink.into();
        state.views.insert(view, View { tab, sink });
    });
}

/// 대화상자를 화면에 알린다. 모르는 웹뷰면 바로 취소로 답한다.
pub fn ask(view: usize, dialog: Dialog, completion: Completion) {
    let id = NEXT.fetch_add(1, Ordering::Relaxed).to_string();
    let mut completion = Some(completion);
    let event = STATE.with_borrow_mut(|state| {
        let v = state.views.get(&view)?;
        let payload = json!({
            "id": id, "tab": v.tab, "kind": dialog.kind, "message": dialog.message,
            "defaultText": dialog.default, "origin": dialog.origin,
        });
        let sink = v.sink.clone();
        let completion = completion.take()?;
        state.pending.insert(id, Pending { view, completion });
        Some((sink, payload))
    });
    if let Some((sink, payload)) = event {
        sink("browser-dialog", payload);
    }
    if let Some(completion) = completion {
        completion(false, None);
    }
}

pub fn answer(id: &str, accept: bool, text: Option<String>) -> bool {
    let entry = STATE.with_borrow_mut(|state| {
        let pending = state.pending.remove(id)?;
        let sink = state.views.get(&pending.view).map(|view| view.sink.clone());
        Some((pending, sink))
    });
    let Some((pending, sink)) = entry else {
        return false;
    };
    (pending.completion)(accept, text);
    if let Some(sink) = sink {
        sink("browser-dialog-closed", json!({ "id": id }));
    }
    true
}

/// 탭을 닫기 전에 남은 대화상자를 모두 취소한다.
pub fn close(view: usize) {
    let ids: Vec<String> = STATE.with_borrow(|state| {
        let of_view = state.pending.iter().filter(|(_, p)| p.view == view);
        of_view.map(|(id, _)| id.clone()).collect()
    });
    for id in ids {
        answer(&id, false, None);
    }
    STATE.with_borrow_mut(|state| state.views.remove(&view));
}

/// dialog 플러그인. 플러그인이 모든 웹뷰에 넣는 스크립트는 페이지의 `alert` · `confirm`을 앱 명령으로 바꾼다. 탭의 페이지는 그 명령을
/// 부르지 못하므로 스크립트를 뺀다.
pub fn plugin<R: Runtime>() -> impl Plugin<R> + 'static {
    struct Scriptless<R: Runtime>(TauriPlugin<R>);
    impl<R: Runtime> Plugin<R> for Scriptless<R> {
        fn name(&self) -> &'static str {
            self.0.name()
        }
        fn initialize(
            &mut self,
            app: &AppHandle<R>,
            config: Value,
        ) -> Result<(), Box<dyn std::error::Error>> {
            self.0.initialize(app, config)
        }
        fn extend_api(&mut self, invoke: Invoke<R>) -> bool {
            self.0.extend_api(invoke)
        }
    }
    Scriptless(tauri_plugin_dialog::init())
}

#[cfg(test)]
mod tests {
    use super::*;

    type Log<T> = Rc<RefCell<Vec<T>>>;

    fn dialog(kind: &'static str) -> Dialog {
        Dialog {
            kind,
            message: "문구".into(),
            default: None,
            origin: "null".into(),
        }
    }

    fn recorded(answers: &Log<bool>) -> Completion {
        let answers = answers.clone();
        Box::new(move |accept, _| answers.borrow_mut().push(accept))
    }

    // 잡는 결함: 답이 두 번 가거나, 탭을 닫아도 답하지 않아 페이지가 멈춘 채 남는다.
    #[test]
    fn answers_once_and_cancels_all_when_view_closes() {
        let events: Log<(String, Value)> = Rc::default();
        let received = events.clone();
        register(
            1,
            "tab-a".into(),
            Box::new(move |name, payload| received.borrow_mut().push((name.into(), payload))),
        );
        let answers: Log<bool> = Rc::default();
        ask(1, dialog("confirm"), recorded(&answers));
        let id = events.borrow()[0].1["id"].as_str().unwrap().to_string();
        assert_eq!(events.borrow()[0].1["tab"], "tab-a");
        assert!(answer(&id, true, None));
        assert!(!answer(&id, false, None));
        assert_eq!(&*answers.borrow(), &[true]);
        assert_eq!(events.borrow()[1].0, "browser-dialog-closed");

        ask(1, dialog("confirm"), recorded(&answers));
        ask(1, dialog("prompt"), recorded(&answers));
        close(1);
        close(1);
        assert_eq!(&*answers.borrow(), &[true, false, false]);
        let closed = |(name, _): &&(String, Value)| name == "browser-dialog-closed";
        assert_eq!(events.borrow().iter().filter(closed).count(), 3);
    }
}
