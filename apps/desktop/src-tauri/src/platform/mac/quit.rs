//! 시스템이 낸 종료 요청(Dock · 재시동 · 로그아웃)과 앱 메뉴의 Quit를 확인 흐름(`crate::quit`)에 건다.

use tauri::menu::{Menu, MenuItem, MenuItemKind};
use tauri::{AppHandle, Manager, Runtime};

use crate::quit::{QUIT_MENU_ID, Quit, on_should_terminate};

/// Dock의 종료·Apple Event quit·`terminate:`는 tao가 받지 않아 확인 없이 끝난다(research 13 7절). tao의 앱 대리자 클래스에
/// `applicationShouldTerminate:`를 걸어 같은 확인 흐름으로 보낸다. 앱을 만들 때(setup, 메인 스레드) 한 번 부른다.
pub fn install<R: Runtime>(app: &AppHandle<R>) {
    use objc2::msg_send;
    use objc2::runtime::{AnyClass, AnyObject};

    let handle = app.clone();
    if let Some(quit) = app.try_state::<Quit>() {
        let reply_app = app.clone();
        // AppKit의 답은 메인 스레드에서 보낸다. 대기가 끝나는 곳(명령·타이머)은 메인 스레드가 아니다.
        let _ = quit.reply.set(Box::new(move |allow| {
            let _ = reply_app.run_on_main_thread(move || unsafe { should_terminate::reply(allow) });
        }));
    }
    if !should_terminate::set_check(Box::new(move || on_should_terminate(&handle))) {
        tracing::warn!("Dock 종료 확인을 이미 걸었다");
        return;
    }
    unsafe {
        let Some(ns_app) = AnyClass::get(c"NSApplication") else {
            tracing::warn!("NSApplication이 없어 Dock 종료를 확인 흐름에 걸지 못했다");
            return;
        };
        let ns_app: *mut AnyObject = msg_send![ns_app, sharedApplication];
        let delegate: *mut AnyObject = msg_send![ns_app, delegate];
        if delegate.is_null() {
            tracing::warn!("앱 대리자가 없어 Dock 종료를 확인 흐름에 걸지 못했다");
            return;
        }
        let class = objc2::ffi::object_getClass(delegate) as *mut AnyClass;
        if let Err(e) = should_terminate::hook_class(class) {
            tracing::warn!("Dock 종료를 확인 흐름에 걸지 못했다: {e}");
        }
    }
}

/// `applicationShouldTerminate:` 걸기. 클래스(또는 상위 클래스)에 이미 구현이 있으면 버리지 않고, 확인 흐름이 막지 않을 때
/// 그 구현의 답을 돌려준다. 확인 흐름이 막으면 취소가 아니라 '나중에 답함'(`NSTerminateLater`)을 돌려주고, 대기가 끝나면
/// `reply`로 답한다 — 취소로 답하면 재시동·로그아웃이 그 앱 때문에 매번 한 번씩 실패한다.
mod should_terminate {
    use objc2::runtime::{AnyClass, AnyObject, Imp, Sel};
    use objc2::{ffi, sel};
    use std::sync::{Mutex, OnceLock};

    pub type Check = Box<dyn Fn() -> bool + Send + Sync>;
    type Handler = unsafe extern "C-unwind" fn(&AnyObject, Sel, *mut AnyObject) -> usize;

    static CHECK: OnceLock<Check> = OnceLock::new();
    /// 건 클래스마다 원래 구현(없으면 None). 클래스 주소로 찾는다.
    static PREVIOUS: Mutex<Vec<(usize, Option<Imp>)>> = Mutex::new(Vec::new());
    // NSApplicationTerminateReply
    pub const TERMINATE_NOW: usize = 1;
    pub const TERMINATE_LATER: usize = 2;

    /// 확인 흐름(멈췄으면 true). 한 번만 걸 수 있다.
    pub fn set_check(check: Check) -> bool {
        CHECK.set(check).is_ok()
    }

    /// 나중에 답하기로 한 종료 요청에 답한다(메인 스레드). 끝내도 좋다는 답은 원래 대리자 구현이 있으면 그 답을 거친다: 취소면
    /// 취소로, '나중에 답함'이면 그 구현이 답하도록 두고, 그 밖이면(또는 구현이 없으면) 끝낸다.
    ///
    /// # Safety
    /// 메인 스레드에서 부른다.
    pub unsafe fn reply(allow: bool) {
        use objc2::msg_send;
        use objc2::runtime::Bool;
        let Some(ns_app) = AnyClass::get(c"NSApplication") else {
            return;
        };
        let ns_app: *mut AnyObject = unsafe { msg_send![ns_app, sharedApplication] };
        let mut answer = allow;
        if allow {
            let delegate: *mut AnyObject = unsafe { msg_send![ns_app, delegate] };
            if !delegate.is_null()
                && let Some(prev) = unsafe { previous_for(&*delegate) }
            {
                let prev = unsafe { std::mem::transmute::<Imp, Handler>(prev) };
                let previous =
                    unsafe { prev(&*delegate, sel!(applicationShouldTerminate:), ns_app) };
                if previous == TERMINATE_LATER {
                    return;
                }
                answer = previous != 0;
            }
        }
        let _: () =
            unsafe { msg_send![ns_app, replyToApplicationShouldTerminate: Bool::new(answer)] };
    }

    /// 받는 객체의 클래스에서 위로 올라가며 건 클래스의 원래 구현을 찾는다.
    unsafe fn previous_for(this: &AnyObject) -> Option<Imp> {
        let table = PREVIOUS.lock().unwrap_or_else(|e| e.into_inner());
        let mut class = unsafe { ffi::object_getClass(this) };
        while !class.is_null() {
            if let Some((_, prev)) = table.iter().find(|(c, _)| *c == class as usize) {
                return *prev;
            }
            class = unsafe { ffi::class_getSuperclass(class) };
        }
        None
    }

    unsafe extern "C-unwind" fn hook(this: &AnyObject, cmd: Sel, sender: *mut AnyObject) -> usize {
        if CHECK.get().is_some_and(|check| check()) {
            return TERMINATE_LATER;
        }
        match unsafe { previous_for(this) } {
            Some(prev) => {
                let prev = unsafe { std::mem::transmute::<Imp, Handler>(prev) };
                unsafe { prev(this, cmd, sender) }
            }
            None => TERMINATE_NOW,
        }
    }

    /// `class`에 건다. 그 클래스에 직접 있는 구현은 바꿔 끼우고, 상위 클래스에서 물려받은 구현은 아래에 더한 구현이 부른다.
    ///
    /// # Safety
    /// `class`는 살아 있는 Objective-C 클래스여야 하고, 메인 스레드에서 부른다.
    pub unsafe fn hook_class(class: *mut AnyClass) -> Result<(), &'static str> {
        let sel = sel!(applicationShouldTerminate:);
        let imp = unsafe { std::mem::transmute::<Handler, Imp>(hook) };
        let method = unsafe { ffi::class_getInstanceMethod(class, sel) };
        let inherited = if method.is_null() {
            None
        } else {
            unsafe { ffi::method_getImplementation(method) }
        };
        if inherited.is_some_and(|p| p as usize == imp as usize) {
            return Err("이미 걸었다");
        }
        let mut table = PREVIOUS.lock().unwrap_or_else(|e| e.into_inner());
        table.retain(|(c, _)| *c != class as usize);
        table.push((class as usize, inherited));
        drop(table);
        // NSUInteger 반환, self·_cmd·sender.
        if unsafe { ffi::class_addMethod(class, sel, imp, c"Q@:@".as_ptr()) }.as_bool() {
            return Ok(());
        }
        // 이 클래스에 직접 있다: 바꿔 끼우고 돌려받은 원래 구현을 쥔다.
        let own = unsafe { ffi::method_setImplementation(method, imp) };
        let mut table = PREVIOUS.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(entry) = table.iter_mut().find(|(c, _)| *c == class as usize) {
            entry.1 = own;
        }
        Ok(())
    }

    #[cfg(test)]
    pub fn check_is_set() -> bool {
        CHECK.get().is_some()
    }
}

/// 기본 메뉴에서 Quit 항목(AppKit `terminate:`로 직행)을 확인 흐름으로 가는 항목으로 바꾸고, 창 닫기(⌘W) 항목을 뺀 앱 메뉴.
pub fn app_menu<R: Runtime>(app: &AppHandle<R>) -> tauri::Result<Menu<R>> {
    let menu = Menu::default(app)?;
    for item in menu.items()? {
        let MenuItemKind::Submenu(submenu) = item else {
            continue;
        };
        for entry in submenu.items()? {
            // 창 닫기(⌘W)는 메뉴가 먼저 받아 창을 닫으므로 뺀다. ⌘W는 화면의 '탭 닫기'다(spec/02 6.8절).
            if let MenuItemKind::Predefined(predefined) = &entry
                && predefined.text()?.starts_with("Close Window")
            {
                submenu.remove(&entry)?;
                continue;
            }
            if let MenuItemKind::Predefined(predefined) = &entry
                && predefined.text()?.starts_with("Quit")
            {
                let label = predefined.text()?;
                submenu.remove(&entry)?;
                submenu.append(&MenuItem::with_id(
                    app,
                    QUIT_MENU_ID,
                    label,
                    true,
                    Some("CmdOrCtrl+Q"),
                )?)?;
            }
        }
    }
    Ok(menu)
}

#[cfg(test)]
mod tests {
    use super::should_terminate;

    /// 잡는 결함: 앱 대리자 클래스가 상위 클래스에서 `applicationShouldTerminate:`를 물려받았을 때 그 답(나중에 끝냄 등)을 버리고
    /// 바로 끝낸다. 클래스에 직접 구현이 있으면 걸지 못해 Dock 종료가 확인 없이 끝난다.
    #[test]
    fn the_dock_quit_hook_keeps_the_delegate_answer_and_defers_when_held() {
        use objc2::runtime::{AnyClass, AnyObject, ClassBuilder, Sel};
        use objc2::{msg_send, sel};
        use std::sync::atomic::{AtomicBool, Ordering};

        static HOLD: AtomicBool = AtomicBool::new(false);
        const BASE_ANSWER: usize = should_terminate::TERMINATE_NOW;
        extern "C-unwind" fn answer(_: &AnyObject, _: Sel, _: *mut AnyObject) -> usize {
            BASE_ANSWER
        }
        assert!(!should_terminate::check_is_set());
        assert!(should_terminate::set_check(Box::new(
            || HOLD.load(Ordering::SeqCst)
        )));

        let object = AnyClass::get(c"NSObject").unwrap();
        let with_answer = |name: &std::ffi::CStr| {
            let mut b = ClassBuilder::new(name, object).unwrap();
            unsafe {
                b.add_method(
                    sel!(applicationShouldTerminate:),
                    answer as extern "C-unwind" fn(_, _, _) -> _,
                )
            };
            b.register()
        };
        let base = with_answer(c"ErganeQuitTestBase");
        let inherits = ClassBuilder::new(c"ErganeQuitTestInherits", base)
            .unwrap()
            .register();
        let own = with_answer(c"ErganeQuitTestOwn");
        for class in [inherits, own] {
            unsafe { should_terminate::hook_class(class as *const AnyClass as *mut AnyClass) }
                .unwrap();
        }
        let ask = |class: &AnyClass| -> usize {
            unsafe {
                let obj: *mut AnyObject = msg_send![class, new];
                let answer: usize =
                    msg_send![obj, applicationShouldTerminate: std::ptr::null_mut::<AnyObject>()];
                let _: () = msg_send![obj, release];
                answer
            }
        };

        assert_eq!(ask(inherits), BASE_ANSWER);
        assert_eq!(ask(own), BASE_ANSWER);
        assert_eq!(ask(base), BASE_ANSWER);
        HOLD.store(true, Ordering::SeqCst);
        // 막았을 때는 취소가 아니라 '나중에 답함'이다(재시동·로그아웃이 취소되지 않게).
        assert_eq!(ask(inherits), should_terminate::TERMINATE_LATER);
        assert_eq!(ask(own), should_terminate::TERMINATE_LATER);
        assert_eq!(ask(base), BASE_ANSWER);
    }
}
