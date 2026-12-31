//! WKUIDelegate 대화상자. WebKit 블록과 상태는 모두 메인 스레드에 둔다.
#[cfg(target_os = "macos")]
mod mac {
    use block2::{Block, RcBlock};
    use objc2::{
        class,
        ffi::class_addMethod,
        msg_send,
        runtime::{AnyClass, AnyObject, Bool, Imp, Sel},
        sel,
    };
    use serde_json::{Value, json};
    use std::{
        cell::RefCell,
        collections::HashMap,
        ffi::c_void,
        ptr::null_mut,
        rc::Rc,
        sync::{
            OnceLock,
            atomic::{AtomicU64, Ordering},
        },
    };

    type Sink = Rc<dyn Fn(&str, Value)>;
    type BoxedSink = Box<dyn Fn(&str, Value)>;
    enum Completion {
        Alert(RcBlock<dyn Fn()>),
        Confirm(RcBlock<dyn Fn(Bool)>),
        Prompt(RcBlock<dyn Fn(*mut AnyObject)>, Option<String>),
    }
    struct Pending {
        view: usize,
        completion: Completion,
    }
    struct View {
        tab: String,
        sink: Sink,
    }
    #[derive(Default)]
    struct State {
        views: HashMap<usize, View>,
        pending: HashMap<String, Pending>,
    }
    thread_local! { static STATE: RefCell<State> = RefCell::new(State::default()); }
    static NEXT: AtomicU64 = AtomicU64::new(1);

    unsafe fn text(value: *mut AnyObject) -> String {
        unsafe { super::super::native::string_for_world(value) }
    }
    unsafe fn ns(value: &str) -> *mut AnyObject {
        unsafe {
            let obj: *mut AnyObject = msg_send![class!(NSString), alloc];
            let obj: *mut AnyObject =
                msg_send![obj, initWithBytes:value.as_ptr(), length:value.len(), encoding:4usize];
            msg_send![obj, autorelease]
        }
    }
    unsafe fn origin(frame: *mut AnyObject) -> String {
        unsafe {
            if frame.is_null() {
                return "null".into();
            }
            let origin: *mut AnyObject = msg_send![frame, securityOrigin];
            if origin.is_null() {
                return "null".into();
            }
            let protocol: *mut AnyObject = msg_send![origin, protocol];
            let host: *mut AnyObject = msg_send![origin, host];
            let port: isize = msg_send![origin, port];
            let scheme = text(protocol);
            let host = text(host);
            if scheme.is_empty() || host.is_empty() {
                return "null".into();
            }
            let host = if host.contains(':') && !host.starts_with('[') {
                format!("[{host}]")
            } else {
                host
            };
            if port == 0 || (scheme == "http" && port == 80) || (scheme == "https" && port == 443) {
                format!("{scheme}://{host}")
            } else {
                format!("{scheme}://{host}:{port}")
            }
        }
    }
    fn finish(completion: Completion, accept: bool, text: Option<String>) {
        match completion {
            Completion::Alert(block) => block.call(()),
            Completion::Confirm(block) => block.call((Bool::new(accept),)),
            Completion::Prompt(block, default) => {
                let value = if accept {
                    text.or(default)
                        .map(|s| unsafe { ns(&s) })
                        .unwrap_or_else(null_mut)
                } else {
                    null_mut()
                };
                block.call((value,));
            }
        }
    }
    fn enqueue(
        view: *mut AnyObject,
        kind: &str,
        message: String,
        default: Option<String>,
        origin: String,
        completion: Completion,
    ) {
        let ptr = view as usize;
        let id = NEXT.fetch_add(1, Ordering::Relaxed).to_string();
        let mut pending = Some(completion);
        let event = STATE.with(|state| {
            let mut state = state.borrow_mut();
            if let Some(v) = state.views.get(&ptr) {
                let tab = v.tab.clone();
                let sink = v.sink.clone();
                let payload = json!({"id":id, "tab":tab, "kind":kind, "message":message, "defaultText":default, "origin":origin});
                state.pending.insert(id, Pending { view: ptr, completion: pending.take().unwrap() });
                Some((sink, payload))
            } else { None }
        });
        if let Some((sink, payload)) = event {
            sink("browser-dialog", payload);
        }
        if let Some(completion) = pending {
            finish(completion, false, None);
        }
    }
    extern "C-unwind" fn alert(
        _: *mut AnyObject,
        _: Sel,
        view: *mut AnyObject,
        message: *mut AnyObject,
        frame: *mut AnyObject,
        block: &Block<dyn Fn()>,
    ) {
        unsafe {
            enqueue(
                view,
                "alert",
                text(message),
                None,
                origin(frame),
                Completion::Alert(block.copy()),
            );
        }
    }
    extern "C-unwind" fn confirm(
        _: *mut AnyObject,
        _: Sel,
        view: *mut AnyObject,
        message: *mut AnyObject,
        frame: *mut AnyObject,
        block: &Block<dyn Fn(Bool)>,
    ) {
        unsafe {
            enqueue(
                view,
                "confirm",
                text(message),
                None,
                origin(frame),
                Completion::Confirm(block.copy()),
            );
        }
    }
    extern "C-unwind" fn prompt(
        _: *mut AnyObject,
        _: Sel,
        view: *mut AnyObject,
        message: *mut AnyObject,
        default: *mut AnyObject,
        frame: *mut AnyObject,
        block: &Block<dyn Fn(*mut AnyObject)>,
    ) {
        unsafe {
            let default = (!default.is_null()).then(|| text(default));
            enqueue(
                view,
                "prompt",
                text(message),
                default.clone(),
                origin(frame),
                Completion::Prompt(block.copy(), default),
            );
        }
    }
    pub fn hook(ptr: *mut c_void) -> bool {
        static HOOKED: OnceLock<bool> = OnceLock::new();
        *HOOKED.get_or_init(|| hook_once(ptr))
    }
    fn hook_once(ptr: *mut c_void) -> bool {
        unsafe {
            let delegate: *mut AnyObject = msg_send![ptr as *mut AnyObject, UIDelegate];
            if delegate.is_null() {
                return false;
            }
            let cls = (&*delegate).class() as *const AnyClass as *mut AnyClass;
            type Alert = extern "C-unwind" fn(
                *mut AnyObject,
                Sel,
                *mut AnyObject,
                *mut AnyObject,
                *mut AnyObject,
                &Block<dyn Fn()>,
            );
            type Confirm = extern "C-unwind" fn(
                *mut AnyObject,
                Sel,
                *mut AnyObject,
                *mut AnyObject,
                *mut AnyObject,
                &Block<dyn Fn(Bool)>,
            );
            type Prompt = extern "C-unwind" fn(
                *mut AnyObject,
                Sel,
                *mut AnyObject,
                *mut AnyObject,
                *mut AnyObject,
                *mut AnyObject,
                &Block<dyn Fn(*mut AnyObject)>,
            );
            let a: Imp = std::mem::transmute::<Alert, Imp>(alert);
            let c: Imp = std::mem::transmute::<Confirm, Imp>(confirm);
            let p: Imp = std::mem::transmute::<Prompt, Imp>(prompt);
            let a = class_addMethod(
                cls,
                sel!(webView:runJavaScriptAlertPanelWithMessage:initiatedByFrame:completionHandler:),
                a,
                c"v@:@@@@?".as_ptr(),
            );
            let c = class_addMethod(
                cls,
                sel!(webView:runJavaScriptConfirmPanelWithMessage:initiatedByFrame:completionHandler:),
                c,
                c"v@:@@@@?".as_ptr(),
            );
            let p = class_addMethod(
                cls,
                sel!(webView:runJavaScriptTextInputPanelWithPrompt:defaultText:initiatedByFrame:completionHandler:),
                p,
                c"v@:@@@@@?".as_ptr(),
            );
            guard_open_panel(cls);
            a.as_bool() && c.as_bool() && p.as_bool()
        }
    }
    type OpenPanel = extern "C-unwind" fn(
        *mut AnyObject,
        Sel,
        *mut AnyObject,
        *mut AnyObject,
        *mut AnyObject,
        &Block<dyn Fn(*mut AnyObject)>,
    );
    static OPEN_PANEL: OnceLock<OpenPanel> = OnceLock::new();

    /// 초점 없는 탭의 파일 칸은 파일 창을 띄우지 않고 취소로 답한다(stage.rs `unattended`). 에이전트는 `browser upload`로 넣는다.
    unsafe fn guard_open_panel(cls: *mut AnyClass) {
        unsafe {
            let name = sel!(webView:runOpenPanelWithParameters:initiatedByFrame:completionHandler:);
            let Some(method) = (*cls).instance_method(name) else {
                return;
            };
            OPEN_PANEL.get_or_init(|| {
                std::mem::transmute::<Imp, OpenPanel>(
                    method.set_implementation(std::mem::transmute::<OpenPanel, Imp>(open_panel)),
                )
            });
        }
    }
    extern "C-unwind" fn open_panel(
        this: *mut AnyObject,
        cmd: Sel,
        view: *mut AnyObject,
        parameters: *mut AnyObject,
        frame: *mut AnyObject,
        block: &Block<dyn Fn(*mut AnyObject)>,
    ) {
        if unsafe { super::super::stage::unattended(view) } {
            block.call((null_mut(),));
        } else if let Some(original) = OPEN_PANEL.get() {
            original(this, cmd, view, parameters, frame, block);
        }
    }
    pub fn register(ptr: *mut c_void, tab: String, sink: BoxedSink) {
        STATE.with(|state| {
            state.borrow_mut().views.insert(
                ptr as usize,
                View {
                    tab,
                    sink: sink.into(),
                },
            );
        });
    }
    pub fn answer(id: &str, accept: bool, text: Option<String>) -> bool {
        let entry = STATE.with(|state| {
            let mut state = state.borrow_mut();
            state.pending.remove(id).map(|pending| {
                let sink = state.views.get(&pending.view).map(|view| view.sink.clone());
                (pending, sink)
            })
        });
        if let Some((pending, sink)) = entry {
            finish(pending.completion, accept, text);
            if let Some(sink) = sink {
                sink("browser-dialog-closed", json!({"id":id}));
            }
            true
        } else {
            false
        }
    }
    pub fn close(ptr: *mut c_void) {
        let (view, pending) = STATE.with(|state| {
            let mut state = state.borrow_mut();
            let view = state.views.remove(&(ptr as usize));
            let ids: Vec<_> = state
                .pending
                .iter()
                .filter(|(_, p)| p.view == ptr as usize)
                .map(|(id, _)| id.clone())
                .collect();
            let pending: Vec<_> = ids
                .into_iter()
                .filter_map(|id| state.pending.remove(&id).map(|p| (id, p)))
                .collect();
            (view, pending)
        });
        for (id, pending) in pending {
            finish(pending.completion, false, None);
            if let Some(view) = &view {
                (view.sink)("browser-dialog-closed", json!({"id":id}));
            }
        }
    }
    #[cfg(test)]
    mod tests {
        use super::*;
        use std::{cell::RefCell, rc::Rc};

        #[test]
        fn answers_once_and_cancels_all_when_view_closes() {
            let events = Rc::new(RefCell::new(Vec::<(String, Value)>::new()));
            let received = events.clone();
            let mut token = 1u8;
            let view = (&mut token as *mut u8).cast::<c_void>();
            register(
                view,
                "tab-a".into(),
                Box::new(move |name, payload| received.borrow_mut().push((name.into(), payload))),
            );
            let confirms = Rc::new(RefCell::new(Vec::new()));
            let recorded = confirms.clone();
            let block =
                RcBlock::new(move |value: Bool| recorded.borrow_mut().push(value.as_bool()));
            enqueue(
                view.cast(),
                "confirm",
                "확인".into(),
                None,
                "https://example.com".into(),
                Completion::Confirm(block.copy()),
            );
            let id = events.borrow()[0].1["id"].as_str().unwrap().to_string();
            assert_eq!(events.borrow()[0].1["tab"], "tab-a");
            assert!(answer(&id, true, None));
            assert!(!answer(&id, false, None));
            assert_eq!(&*confirms.borrow(), &[true]);
            assert_eq!(events.borrow()[1].0, "browser-dialog-closed");

            let recorded = confirms.clone();
            let block =
                RcBlock::new(move |value: Bool| recorded.borrow_mut().push(value.as_bool()));
            enqueue(
                view.cast(),
                "confirm",
                "취소".into(),
                None,
                "null".into(),
                Completion::Confirm(block.copy()),
            );
            let prompts = Rc::new(RefCell::new(Vec::new()));
            let recorded = prompts.clone();
            let block = RcBlock::new(move |value: *mut AnyObject| {
                recorded.borrow_mut().push(!value.is_null())
            });
            enqueue(
                view.cast(),
                "prompt",
                "입력".into(),
                Some("기본".into()),
                "null".into(),
                Completion::Prompt(block.copy(), Some("기본".into())),
            );
            close(view);
            close(view);
            assert_eq!(&*confirms.borrow(), &[true, false]);
            assert_eq!(&*prompts.borrow(), &[false]);
            assert_eq!(
                events
                    .borrow()
                    .iter()
                    .filter(|(name, _)| name == "browser-dialog-closed")
                    .count(),
                3
            );
        }

        #[test]
        fn prompt_accepts_explicit_and_default_text() {
            let events = Rc::new(RefCell::new(Vec::<Value>::new()));
            let received = events.clone();
            let mut token = 2u8;
            let view = (&mut token as *mut u8).cast::<c_void>();
            register(
                view,
                "tab-b".into(),
                Box::new(move |name, payload| {
                    if name == "browser-dialog" {
                        received.borrow_mut().push(payload);
                    }
                }),
            );
            let values = Rc::new(RefCell::new(Vec::new()));
            for supplied in [None, Some("입력".to_string())] {
                let recorded = values.clone();
                let block = RcBlock::new(move |value: *mut AnyObject| {
                    recorded.borrow_mut().push(unsafe { text(value) })
                });
                enqueue(
                    view.cast(),
                    "prompt",
                    "문구".into(),
                    Some("기본".into()),
                    "null".into(),
                    Completion::Prompt(block.copy(), Some("기본".into())),
                );
                let id = events.borrow().last().unwrap()["id"]
                    .as_str()
                    .unwrap()
                    .to_string();
                assert!(answer(&id, true, supplied));
            }
            assert_eq!(&*values.borrow(), &["기본", "입력"]);
            close(view);
        }

        #[test]
        fn alert_completes_even_when_dismissed() {
            let events = Rc::new(RefCell::new(Vec::<Value>::new()));
            let received = events.clone();
            let mut token = 3u8;
            let view = (&mut token as *mut u8).cast::<c_void>();
            register(
                view,
                "tab-c".into(),
                Box::new(move |name, payload| {
                    if name == "browser-dialog" {
                        received.borrow_mut().push(payload);
                    }
                }),
            );
            let count = Rc::new(RefCell::new(0));
            let recorded = count.clone();
            {
                let block = block2::StackBlock::new(move || *recorded.borrow_mut() += 1);
                alert(
                    null_mut(),
                    sel!(description),
                    view.cast(),
                    null_mut(),
                    null_mut(),
                    &block,
                );
            }
            let id = events.borrow()[0]["id"].as_str().unwrap().to_string();
            assert!(answer(&id, false, None));
            assert!(!answer(&id, true, None));
            assert_eq!(*count.borrow(), 1);
            close(view);
        }
    }
}
#[cfg(target_os = "macos")]
pub use mac::{answer, close, hook, register};
#[cfg(not(target_os = "macos"))]
mod other {
    use serde_json::Value;
    use std::ffi::c_void;
    pub fn hook(_: *mut c_void) -> bool {
        false
    }
    pub fn register(_: *mut c_void, _: String, _: Box<dyn Fn(&str, Value)>) {}
    pub fn answer(_: &str, _: bool, _: Option<String>) -> bool {
        false
    }
    pub fn close(_: *mut c_void) {}
}
#[cfg(not(target_os = "macos"))]
pub use other::{answer, close, hook, register};
