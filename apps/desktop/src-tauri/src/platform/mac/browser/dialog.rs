//! WKUIDelegate 대화상자. WebKit 블록은 메인 스레드에 둔다.

use block2::Block;
use objc2::{
    class,
    ffi::class_addMethod,
    msg_send,
    runtime::{AnyClass, AnyObject, Bool, Imp, Sel},
    sel,
};
use std::{ffi::c_void, ptr::null_mut, sync::OnceLock};

use crate::browser::dialog::{self, Dialog};

unsafe fn text(value: *mut AnyObject) -> String {
    unsafe { super::native::string(value) }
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
extern "C-unwind" fn alert(
    _: *mut AnyObject,
    _: Sel,
    view: *mut AnyObject,
    message: *mut AnyObject,
    frame: *mut AnyObject,
    block: &Block<dyn Fn()>,
) {
    unsafe {
        let block = block.copy();
        dialog::ask(
            view as usize,
            Dialog {
                kind: "alert",
                message: text(message),
                default: None,
                origin: origin(frame),
            },
            Box::new(move |_, _| block.call(())),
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
        let block = block.copy();
        dialog::ask(
            view as usize,
            Dialog {
                kind: "confirm",
                message: text(message),
                default: None,
                origin: origin(frame),
            },
            Box::new(move |accept, _| block.call((Bool::new(accept),))),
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
        let block = block.copy();
        dialog::ask(
            view as usize,
            Dialog {
                kind: "prompt",
                message: text(message),
                default: default.clone(),
                origin: origin(frame),
            },
            Box::new(move |accept, typed| {
                let value = typed.or(default).filter(|_| accept);
                block.call((value.map_or_else(null_mut, |s| ns(&s)),));
            }),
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
            std::mem::transmute::<Imp, OpenPanel>(method.set_implementation(std::mem::transmute::<
                OpenPanel,
                Imp,
            >(
                open_panel
            )))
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
    if unsafe { super::stage::unattended(view) } {
        block.call((null_mut(),));
    } else if let Some(original) = OPEN_PANEL.get() {
        original(this, cmd, view, parameters, frame, block);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;
    use std::{cell::RefCell, rc::Rc};

    // 잡는 결함: 답을 나중에 줄 때 WebKit의 블록이 이미 사라졌다. 기본 글을 둔 prompt를 글 없이 받아들이면 빈 글이 간다.
    #[test]
    fn prompt_accepts_explicit_and_default_text() {
        let events = Rc::new(RefCell::new(Vec::<Value>::new()));
        let received = events.clone();
        let mut token = 2u8;
        let view = (&mut token as *mut u8).cast::<AnyObject>();
        dialog::register(
            view as usize,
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
            {
                let block = block2::StackBlock::new(move |value: *mut AnyObject| {
                    recorded.borrow_mut().push(unsafe { text(value) })
                });
                unsafe {
                    prompt(
                        null_mut(),
                        sel!(description),
                        view,
                        ns("문구"),
                        ns("기본"),
                        null_mut(),
                        &block,
                    );
                }
            }
            let id = events.borrow().last().unwrap()["id"]
                .as_str()
                .unwrap()
                .to_string();
            assert!(dialog::answer(&id, true, supplied));
        }
        assert_eq!(&*values.borrow(), &["기본", "입력"]);
        dialog::close(view as usize);
    }
}
