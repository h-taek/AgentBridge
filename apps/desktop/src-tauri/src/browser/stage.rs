//! 탭 웹뷰를 감싸 자리와 보이는 크기를 정하는 뷰(research/13 19절).
//!
//! 뷰포트 크기를 고정하면 웹뷰는 그 크기 그대로 두고, 이 뷰가 좌표계째 줄여 탭 자리에 보인다. 웹뷰를 작게 두고 페이지 배치만 키우면
//! WebKit이 `svh` · 스크롤 연동 효과 · 스크롤 자리를 작은 크기로 셈한다. 좌표계를 줄이므로 AppKit이 클릭 · 스크롤 · 입력기 창의
//! 좌표를 알아서 바꾼다.

#[cfg(target_os = "macos")]
mod imp {
    use std::ffi::c_void;
    use std::ptr::null_mut;
    use std::sync::OnceLock;

    use objc2::runtime::{AnyClass, AnyObject, Bool, ClassBuilder, Imp, Sel};
    use objc2::{class, msg_send, sel};
    use objc2_foundation::{NSPoint, NSRange, NSRect, NSSize, NSString};

    use super::super::emulation::density;
    use super::super::policy::Bounds;

    fn stage_class() -> &'static AnyClass {
        static CLASS: OnceLock<&'static AnyClass> = OnceLock::new();
        extern "C-unwind" fn flipped(_this: *mut AnyObject, _cmd: Sel) -> Bool {
            Bool::YES
        }
        // 배율이 다른 모니터로 옮겼다.
        extern "C-unwind" fn backing_changed(this: *mut AnyObject, _cmd: Sel) {
            unsafe {
                let _: () = msg_send![
                    super(&*this, class!(NSView)),
                    viewDidChangeBackingProperties
                ];
                set_density(this);
            }
        }
        CLASS.get_or_init(|| {
            shrink_select_menus();
            guard_context_menus();
            let mut b =
                ClassBuilder::new(c"ErganeTabStage", class!(NSView)).expect("한 번만 등록한다");
            unsafe {
                b.add_method(
                    sel!(isFlipped),
                    flipped as extern "C-unwind" fn(*mut AnyObject, Sel) -> Bool,
                );
                b.add_method(
                    sel!(viewDidChangeBackingProperties),
                    backing_changed as extern "C-unwind" fn(*mut AnyObject, Sel),
                );
            }
            b.register()
        })
    }

    type PopUp = unsafe extern "C-unwind" fn(
        *mut AnyObject,
        Sel,
        *mut AnyObject,
        NSPoint,
        f64,
        *mut AnyObject,
        isize,
        *mut AnyObject,
        usize,
        *mut AnyObject,
    );
    static POP_UP: OnceLock<PopUp> = OnceLock::new();

    /// 페이지의 `<select>` 목록을 감싼 뷰의 배율로 줄여 띄우게 한다. 목록은 페이지가 아니라 macOS 메뉴인데 WebKit이 글꼴과 폭을 페이지
    /// 크기로 넘겨서, 그대로 두면 줄여 보이는 페이지 위에 목록만 크게 뜬다. AppKit의 비공개 메서드라 없으면 크게 뜨는 대로 둔다.
    fn shrink_select_menus() {
        let name = sel!(popUpMenu:atLocation:width:forView:withSelectedItem:withFont:withFlags:withOptions:);
        let Some(method) =
            AnyClass::get(c"NSCocoaMenuImpl").and_then(|class| class.instance_method(name))
        else {
            tracing::warn!("macOS가 목록을 띄우는 메서드가 없어 목록 크기를 맞추지 못한다");
            return;
        };
        // 인자가 위 PopUp과 같은 메서드이고, 원래 구현은 바꾸기 전에 담아 둔다.
        unsafe {
            let _ = POP_UP.set(std::mem::transmute::<Imp, PopUp>(method.implementation()));
            method.set_implementation(std::mem::transmute::<PopUp, Imp>(pop_up));
        }
    }

    unsafe extern "C-unwind" fn pop_up(
        this: *mut AnyObject,
        cmd: Sel,
        menu: *mut AnyObject,
        at: NSPoint,
        width: f64,
        view: *mut AnyObject,
        selected: isize,
        font: *mut AnyObject,
        flags: usize,
        options: *mut AnyObject,
    ) {
        let Some(original) = POP_UP.get() else { return };
        unsafe {
            if unattended(view) {
                return;
            }
            let shown = shown_scale(view);
            let mut font = font;
            if shown != 1.0 {
                font = scaled_font(font, shown);
                scale_titles(menu, shown);
            }
            original(
                this,
                cmd,
                menu,
                at,
                width * shown,
                view,
                selected,
                font,
                flags,
                options,
            );
        }
    }

    type ContextMenu = unsafe extern "C-unwind" fn(
        *mut AnyObject,
        Sel,
        *mut AnyObject,
        *mut AnyObject,
        *mut AnyObject,
    );
    static CONTEXT_MENU: OnceLock<ContextMenu> = OnceLock::new();

    /// 초점 없는 탭의 오른쪽 클릭 메뉴를 막는다. 페이지는 `contextmenu` 이벤트를 그대로 받는다.
    fn guard_context_menus() {
        let method = class!(NSMenu)
            .class_method(sel!(popUpContextMenu:withEvent:forView:))
            .expect("NSMenu가 가진 메서드다");
        // 인자가 위 ContextMenu와 같은 메서드이고, 원래 구현은 바꾸기 전에 담아 둔다.
        unsafe {
            let _ = CONTEXT_MENU.set(std::mem::transmute::<Imp, ContextMenu>(
                method.implementation(),
            ));
            method.set_implementation(std::mem::transmute::<ContextMenu, Imp>(context_menu));
        }
    }

    unsafe extern "C-unwind" fn context_menu(
        this: *mut AnyObject,
        cmd: Sel,
        menu: *mut AnyObject,
        event: *mut AnyObject,
        view: *mut AnyObject,
    ) {
        let Some(original) = CONTEXT_MENU.get() else {
            return;
        };
        unsafe {
            if !unattended(view) {
                original(this, cmd, menu, event, view);
            }
        }
    }

    /// `view`를 품은 감싼 뷰가 페이지를 몇 배로 보이는가. 탭 안의 뷰가 아니면 1이다.
    unsafe fn shown_scale(view: *mut AnyObject) -> f64 {
        unsafe {
            let stage = around(view);
            if stage.is_null() {
                return 1.0;
            }
            let frame: NSRect = msg_send![stage, frame];
            let bounds: NSRect = msg_send![stage, bounds];
            frame.size.width / bounds.size.width
        }
    }

    unsafe fn scaled_font(font: *mut AnyObject, by: f64) -> *mut AnyObject {
        unsafe {
            if font.is_null() {
                return font;
            }
            let size: f64 = msg_send![font, pointSize];
            let kind: *mut AnyObject = msg_send![font, fontDescriptor];
            msg_send![class!(NSFont), fontWithDescriptor: kind, size: size * by]
        }
    }

    /// 메뉴 항목의 글꼴을 `by`배로 바꾼다. WebKit은 항목마다 글 전체에 글꼴 하나를 건다.
    unsafe fn scale_titles(menu: *mut AnyObject, by: f64) {
        unsafe {
            let key = NSString::from_str("NSFont");
            let count: isize = msg_send![menu, numberOfItems];
            for i in 0..count {
                let item: *mut AnyObject = msg_send![menu, itemAtIndex: i];
                let title: *mut AnyObject = msg_send![item, attributedTitle];
                if title.is_null() {
                    continue;
                }
                let length: usize = msg_send![title, length];
                if length == 0 {
                    continue;
                }
                let font: *mut AnyObject = msg_send![title, attribute: &*key, atIndex: 0usize, effectiveRange: null_mut::<NSRange>()];
                let font = scaled_font(font, by);
                if font.is_null() {
                    continue;
                }
                let title: *mut AnyObject = msg_send![title, mutableCopy];
                let _: () = msg_send![title, addAttribute: &*key, value: font, range: NSRange::new(0, length)];
                let _: () = msg_send![item, setAttributedTitle: title];
                let _: () = msg_send![title, release];
            }
        }
    }

    /// 탭 웹뷰를 감싼 뷰. 감싸지 않았으면 null이다.
    pub unsafe fn of(tab: *mut AnyObject) -> *mut AnyObject {
        unsafe {
            let v: *mut AnyObject = msg_send![tab, superview];
            if v.is_null() {
                return v;
            }
            let ours: bool = msg_send![v, isKindOfClass: stage_class()];
            if ours { v } else { null_mut() }
        }
    }

    /// `responder`를 품은 감싼 뷰. 탭 안의 뷰가 아니면 null이다.
    pub unsafe fn around(responder: *mut AnyObject) -> *mut AnyObject {
        unsafe {
            if responder.is_null() {
                return null_mut();
            }
            let is_view: bool = msg_send![responder, isKindOfClass: class!(NSView)];
            let mut v = if is_view { responder } else { null_mut() };
            while !v.is_null() {
                let ours: bool = msg_send![v, isKindOfClass: stage_class()];
                if ours {
                    return v;
                }
                v = msg_send![v, superview];
            }
            null_mut()
        }
    }

    /// `view`가 키보드 초점이 없는 탭 안에 있는가. 사용자가 누른 탭은 초점을 먼저 받으므로, 이 탭이 띄우려는 메뉴와 창은 에이전트의
    /// 조작에서 온 것이다. 메뉴와 창은 사용자의 키보드를 가져가므로 띄우지 않는다.
    pub unsafe fn unattended(view: *mut AnyObject) -> bool {
        unsafe {
            let stage = around(view);
            if stage.is_null() {
                return false;
            }
            let window: *mut AnyObject = msg_send![stage, window];
            if window.is_null() {
                return true;
            }
            let first: *mut AnyObject = msg_send![window, firstResponder];
            around(first) != stage
        }
    }

    /// 감싼 뷰 `v` 안의 탭 웹뷰. `v`가 감싼 뷰가 아니면 null이다.
    pub unsafe fn web_in(v: *mut AnyObject) -> *mut AnyObject {
        unsafe {
            let ours: bool = msg_send![v, isKindOfClass: stage_class()];
            if !ours {
                return null_mut();
            }
            let subviews: *mut AnyObject = msg_send![v, subviews];
            msg_send![subviews, firstObject]
        }
    }

    /// `parent` 안의 감싼 뷰 가운데 맨 아래 것.
    pub unsafe fn lowest_in(parent: *mut AnyObject) -> Option<*mut AnyObject> {
        unsafe {
            let views: *mut AnyObject = msg_send![parent, subviews];
            let count: usize = msg_send![views, count];
            (0..count)
                .map(|i| msg_send![views, objectAtIndex: i])
                .find(|v| !web_in(*v).is_null())
        }
    }

    /// 탭 웹뷰를 감싸 같은 부모 안에서 `above` 바로 아래에 둔다.
    pub unsafe fn wrap(tab: *mut AnyObject, parent: *mut AnyObject, above: *mut AnyObject) {
        unsafe {
            let frame: NSRect = msg_send![tab, frame];
            let mask: usize = msg_send![tab, autoresizingMask];
            // alloc/init(+1) 뒤 부모가 붙잡고(+1), 우리 몫은 놓는다.
            let stage: *mut AnyObject = msg_send![stage_class(), alloc];
            let stage: *mut AnyObject = msg_send![stage, initWithFrame: frame];
            let _: () = msg_send![stage, setAutoresizingMask: mask];
            let _: () = msg_send![stage, setAutoresizesSubviews: false];
            // NSWindowBelow = -1
            let _: () =
                msg_send![parent, addSubview: stage, positioned: -1isize, relativeTo: above];
            let _: () = msg_send![stage, addSubview: tab];
            let _: () = msg_send![tab, setAutoresizingMask: 0usize];
            let _: () = msg_send![tab, setFrame: NSRect::new(NSPoint::new(0.0, 0.0), frame.size)];
            let _: () = msg_send![stage, release];
        }
    }

    /// 탭 웹뷰의 자리(`frame`, 창 왼쪽 위 기준)를 정한다. `page`(고정한 뷰포트 크기)가 있으면 웹뷰를 그 크기로 두고 `zoom`배로
    /// 줄여 보이고, 없으면 자리를 채우고 페이지를 `zoom`배로 확대한다.
    pub fn place(tab: *mut c_void, frame: Bounds, page: Option<(u32, u32)>, zoom: f64) {
        // with_webview가 넘긴 살아 있는 웹뷰이고, 감싼 뷰와 그 부모는 웹뷰가 창에 있는 동안 산다.
        unsafe {
            let tab = tab as *mut AnyObject;
            let stage = of(tab);
            if stage.is_null() {
                tracing::warn!("탭 웹뷰를 감싼 뷰가 없어 자리를 옮기지 못했다");
                return;
            }
            let parent: *mut AnyObject = msg_send![stage, superview];
            let flipped: bool = msg_send![parent, isFlipped];
            let around: NSRect = msg_send![parent, frame];
            let y = if flipped {
                frame.y
            } else {
                around.size.height - frame.y - frame.height
            };
            let size = NSSize::new(frame.width, frame.height);
            let _: () = msg_send![stage, setFrame: NSRect::new(NSPoint::new(frame.x, y), size)];
            let (inside, web, page_zoom) = match page {
                // 자리의 높이는 픽셀에 맞춰 올린 값이라 좌표계의 높이는 자리에서 거꾸로 구한다.
                Some((w, h)) => (
                    NSSize::new(f64::from(w), frame.height / zoom),
                    NSSize::new(f64::from(w), f64::from(h)),
                    1.0,
                ),
                None => (size, size, zoom),
            };
            let _: () = msg_send![stage, setBoundsSize: inside];
            let _: () = msg_send![tab, setFrame: NSRect::new(NSPoint::new(0.0, 0.0), web)];
            let _: () = msg_send![tab, setPageZoom: page_zoom];
            set_density(stage);
        }
    }

    /// 페이지를 그리는 픽셀 배율을 보이는 크기에 맞춘다. WebKit의 비공개 설정이라 없으면 창의 배율로 그린다.
    unsafe fn set_density(stage: *mut AnyObject) {
        unsafe {
            let tab = web_in(stage);
            let window: *mut AnyObject = msg_send![stage, window];
            if tab.is_null() || window.is_null() {
                return;
            }
            let known: bool =
                msg_send![tab, respondsToSelector: sel!(_setOverrideDeviceScaleFactor:)];
            if !known {
                return;
            }
            let frame: NSRect = msg_send![stage, frame];
            let bounds: NSRect = msg_send![stage, bounds];
            let backing: f64 = msg_send![window, backingScaleFactor];
            let to = density(frame.size.width / bounds.size.width, backing);
            let _: () = msg_send![tab, _setOverrideDeviceScaleFactor: to];
        }
    }

    /// 다른 창으로 옮기기 전에 감싼 뷰를 떼고 웹뷰의 가로 자리를 `x`로 둔다. 다시 감싸면 그 자리에 놓인다.
    pub fn lift(tab: *mut c_void, x: f64) {
        remove(tab);
        // with_webview가 넘긴 살아 있는 웹뷰다.
        unsafe {
            let tab = tab as *mut AnyObject;
            let frame: NSRect = msg_send![tab, frame];
            let _: () = msg_send![tab, setFrameOrigin: NSPoint::new(x, frame.origin.y)];
        }
    }

    /// 탭을 닫기 전에 감싼 뷰를 창에서 뗀다. 웹뷰는 wry가 놓는다.
    pub fn remove(tab: *mut c_void) {
        unsafe {
            let stage = of(tab as *mut AnyObject);
            if !stage.is_null() {
                let _: () = msg_send![stage, removeFromSuperview];
            }
        }
    }
}

#[cfg(not(target_os = "macos"))]
mod imp {
    use std::ffi::c_void;

    use super::super::policy::Bounds;

    pub fn place(_tab: *mut c_void, _frame: Bounds, _page: Option<(u32, u32)>, _zoom: f64) {}
    pub fn lift(_tab: *mut c_void, _x: f64) {}
    pub fn remove(_tab: *mut c_void) {}
}

#[cfg(target_os = "macos")]
pub(super) use imp::{around, lowest_in, of, unattended, web_in, wrap};
pub use imp::{lift, place, remove};
