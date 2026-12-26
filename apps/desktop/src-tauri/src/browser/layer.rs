//! 브라우저 탭 웹뷰를 앱 화면(메인 웹뷰) 아래에 두는 일(spec/03 데스크톱 절, 계획 01 4.4절, research 13 11절).
//!
//! - 탭 웹뷰는 붙인 뒤 같은 부모(창의 contentView) 안에서 메인 아래로 옮긴다(`sink`). 앱 화면은 그 자리 바탕에 구멍을 낸다.
//! - 메인의 `hitTest:`는 '화면이 알린 탭 자리(구멍) 안의 보이는 탭 웹뷰 위이고 위에 뜬 면 밖'이면 nil을 돌려 클릭·스크롤을
//!   아래로 넘긴다. 구멍 밖은 앱 화면이 덮어 그리므로, 네이티브로 숨지 않은 탭 웹뷰가 남아 있어도 입력을 넘기지 않는다.
//! - 창은 마우스 누름을 `hitTest:`를 묻지 않고 메인에 보낸다(research 13 11절). 그래서 메인의 누름·끌기·뗌과 스크롤·확대
//!   메서드가 같은 판정으로 탭 웹뷰의 것을 대신 부른다. 끌기·뗌은 누름을 넘긴 탭으로 간다.
//! - 파일 끌기는 `hitTest:`를 타지 않고 맨 위 뷰(메인)가 받으므로, 메인의 끌기 메서드가 같은 판정으로 탭 웹뷰의 것을 대신 부른다.
//! - 위에 뜬 면의 흐림은 CSS가 아래 웹뷰를 흐리지 못하므로, 면 자리마다 macOS 흐림 판을 두 웹뷰 사이에 깐다(`set_overlays`).
//! - 메서드는 웹뷰 클래스(wry `WryWebView`)에 한 번 바꿔 넣고 그 안에서 메인인지 가른다. 객체의 클래스를 바꾸면 KVO가 만든
//!   클래스와 부딪혀 죽는다(research 13 11절). KVO 클래스는 이 메서드들을 다시 정의하지 않아 바탕 클래스를 바꾸면 둘 다 따른다.
//!
//! 좌표: 화면이 알리는 사각형은 메인 CSS px이고, 메인 뷰 좌표는 그것에 `pageZoom`(앱 배율)을 곱한 값이다.

use serde::Deserialize;

/// 화면이 알리는 흐림 판 자리(메인 CSS px). `corners`는 둥글릴 모서리: 1 왼쪽 위, 2 오른쪽 위, 4 왼쪽 아래, 8 오른쪽 아래.
#[derive(Debug, Clone, Copy, Deserialize, PartialEq)]
pub struct Glass {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    pub radius: f64,
    pub corners: u8,
}

/// 메인 CSS px 사각형 안에 점이 있는가.
pub fn contains(rects: &[[f64; 4]], x: f64, y: f64) -> bool {
    rects
        .iter()
        .any(|r| x >= r[0] && x < r[0] + r[2] && y >= r[1] && y < r[1] + r[3])
}

#[cfg(target_os = "macos")]
mod imp {
    use std::ffi::{CStr, c_char, c_void};
    use std::ptr::null_mut;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Mutex, OnceLock};

    use objc2::ffi::class_replaceMethod;
    use objc2::runtime::{AnyClass, AnyObject, Bool, ClassBuilder, Imp, Sel};
    use objc2::{class, msg_send, sel};
    use objc2_foundation::{NSPoint, NSRect, NSSize};

    use super::{Glass, contains};

    /// 메인 웹뷰 포인터(한 번 정해지면 앱이 끝날 때까지 같다).
    static MAIN: AtomicUsize = AtomicUsize::new(0);
    /// 위에 뜬 면의 사각형(메인 CSS px). 이 안의 클릭·끌기는 메인이 받는다.
    static HITS: Mutex<Vec<[f64; 4]>> = Mutex::new(Vec::new());
    /// 화면이 탭 웹뷰를 보여 주는 자리(구멍, 메인 CSS px). 이 밖의 클릭·끌기는 메인이 받는다.
    static HOLES: Mutex<Vec<[f64; 4]>> = Mutex::new(Vec::new());
    /// 깔아 둔 흐림 판(뷰 포인터).
    static GLASS: Mutex<Vec<usize>> = Mutex::new(Vec::new());
    /// 끌기가 지금 넘어가 있는 탭 웹뷰(없으면 0 — 메인이 받는다).
    static DRAG: AtomicUsize = AtomicUsize::new(0);

    /// 바꿔 넣기 전의 구현.
    struct Orig {
        hit: Imp,
        entered: Imp,
        updated: Imp,
        exited: Imp,
        prepare: Imp,
        perform: Imp,
        conclude: Imp,
        /// `pointer_selectors()`의 원래 구현(같은 순서).
        pointer: Vec<(Sel, Imp)>,
    }
    static ORIG: OnceLock<Orig> = OnceLock::new();
    /// 사용자가 탭 웹뷰를 눌렀을 때 그 포인터로 부른다. 에이전트의 클릭은 탭 웹뷰에 바로 가서 여기를 지나지 않는다.
    static PRESSED: OnceLock<Box<dyn Fn(usize) + Send + Sync>> = OnceLock::new();

    type HitFn = extern "C-unwind" fn(*mut AnyObject, Sel, NSPoint) -> *mut AnyObject;
    type OpFn = extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject) -> usize;
    type VoidFn = extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject);
    type BoolFn = extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject) -> Bool;

    fn orig() -> &'static Orig {
        ORIG.get().expect("install이 먼저 불린다")
    }

    fn is_main(this: *mut AnyObject) -> bool {
        this as usize == MAIN.load(Ordering::Relaxed)
    }

    /// 부모 좌표의 점 `p`를 메인 CSS px로.
    unsafe fn css_point(main: *mut AnyObject, parent: *mut AnyObject, p: NSPoint) -> (f64, f64) {
        unsafe {
            let local: NSPoint = msg_send![main, convertPoint: p, fromView: parent];
            let zoom: f64 = msg_send![main, pageZoom];
            (local.x / zoom, local.y / zoom)
        }
    }

    /// 부모 좌표의 점 `p`가 메인이 받을 자리(위에 뜬 면)인가.
    unsafe fn on_overlay(main: *mut AnyObject, parent: *mut AnyObject, p: NSPoint) -> bool {
        let (x, y) = unsafe { css_point(main, parent, p) };
        contains(&HITS.lock().unwrap(), x, y)
    }

    /// 부모 좌표의 점 `p` 아래 보이는 탭 웹뷰(메인 말고 다른 WKWebView). 화면이 알린 구멍 밖이면 null이다.
    unsafe fn tab_under(
        main: *mut AnyObject,
        parent: *mut AnyObject,
        p: NSPoint,
    ) -> *mut AnyObject {
        unsafe {
            let (x, y) = css_point(main, parent, p);
            if !contains(&HOLES.lock().unwrap(), x, y) {
                return null_mut();
            }
            let subviews: *mut AnyObject = msg_send![parent, subviews];
            let count: usize = msg_send![subviews, count];
            for i in 0..count {
                let v: *mut AnyObject = msg_send![subviews, objectAtIndex: i];
                if v == main {
                    continue;
                }
                let web: bool = msg_send![v, isKindOfClass: class!(WKWebView)];
                let hidden: bool = msg_send![v, isHidden];
                if !web || hidden {
                    continue;
                }
                let f: NSRect = msg_send![v, frame];
                if p.x >= f.origin.x
                    && p.x < f.origin.x + f.size.width
                    && p.y >= f.origin.y
                    && p.y < f.origin.y + f.size.height
                {
                    return v;
                }
            }
            null_mut()
        }
    }

    extern "C-unwind" fn hit(this: *mut AnyObject, cmd: Sel, p: NSPoint) -> *mut AnyObject {
        let f: HitFn = unsafe { std::mem::transmute(orig().hit) };
        let r = f(this, cmd, p);
        if r.is_null() || !is_main(this) {
            return r;
        }
        // AppKit이 넘긴 `this`는 살아 있는 메인 웹뷰다.
        unsafe {
            let parent: *mut AnyObject = msg_send![this, superview];
            if parent.is_null()
                || on_overlay(this, parent, p)
                || tab_under(this, parent, p).is_null()
            {
                r
            } else {
                null_mut()
            }
        }
    }

    /// 메인이 받아 탭 웹뷰로 넘기는 마우스·스크롤 메서드.
    fn pointer_selectors() -> [Sel; 12] {
        [
            sel!(mouseDown:),
            sel!(mouseDragged:),
            sel!(mouseUp:),
            sel!(rightMouseDown:),
            sel!(rightMouseDragged:),
            sel!(rightMouseUp:),
            sel!(otherMouseDown:),
            sel!(otherMouseDragged:),
            sel!(otherMouseUp:),
            sel!(scrollWheel:),
            sel!(magnifyWithEvent:),
            sel!(smartMagnifyWithEvent:),
        ]
    }

    /// 누름을 넘긴 탭 웹뷰. 끌기·뗌을 같은 곳으로 보낸다.
    static PRESS: AtomicUsize = AtomicUsize::new(0);

    /// `view`가 아직 메인과 같은 부모 안에 있는가(누름과 뗌 사이에 탭이 닫혔을 수 있다).
    unsafe fn still_there(main: *mut AnyObject, view: *mut AnyObject) -> bool {
        unsafe {
            let parent: *mut AnyObject = msg_send![main, superview];
            if parent.is_null() || view.is_null() {
                return false;
            }
            let subviews: *mut AnyObject = msg_send![parent, subviews];
            let has: bool = msg_send![subviews, containsObject: view];
            has
        }
    }

    /// 마우스 신호 위치 아래 넘길 탭 웹뷰. 메인이 받을 자리면 null.
    unsafe fn event_target(main: *mut AnyObject, event: *mut AnyObject) -> *mut AnyObject {
        unsafe {
            let parent: *mut AnyObject = msg_send![main, superview];
            if parent.is_null() {
                return null_mut();
            }
            let at: NSPoint = msg_send![event, locationInWindow];
            let p: NSPoint = msg_send![parent, convertPoint: at, fromView: null_mut::<AnyObject>()];
            if on_overlay(main, parent, p) {
                return null_mut();
            }
            tab_under(main, parent, p)
        }
    }

    extern "C-unwind" fn pointer(this: *mut AnyObject, cmd: Sel, event: *mut AnyObject) {
        let Some(&(_, imp)) = orig().pointer.iter().find(|(s, _)| *s == cmd) else {
            return;
        };
        let f: VoidFn = unsafe { std::mem::transmute(imp) };
        if !is_main(this) || event.is_null() {
            return f(this, cmd, event);
        }
        // AppKit이 넘긴 `this`는 살아 있는 메인 웹뷰, `event`는 살아 있는 NSEvent다.
        let target = unsafe {
            let kind: usize = msg_send![event, type];
            match kind {
                // 왼쪽 · 오른쪽 · 가운데 누름: 그 자리 탭으로 넘기고 키보드 초점도 그 탭으로.
                1 | 3 | 25 => {
                    let t = event_target(this, event);
                    PRESS.store(t as usize, Ordering::Relaxed);
                    if !t.is_null() {
                        let window: *mut AnyObject = msg_send![this, window];
                        let _: Bool = msg_send![window, makeFirstResponder: t];
                        if let Some(pressed) = PRESSED.get() {
                            pressed(t as usize);
                        }
                    }
                    t
                }
                // 끌기 · 뗌: 누름을 넘긴 탭으로.
                6 | 7 | 27 => PRESS.load(Ordering::Relaxed) as *mut AnyObject,
                2 | 4 | 26 => PRESS.swap(0, Ordering::Relaxed) as *mut AnyObject,
                _ => event_target(this, event),
            }
        };
        let target = if unsafe { still_there(this, target) } {
            target
        } else {
            null_mut()
        };
        f(who(this, target), cmd, event)
    }

    /// 끌기 위치 아래 넘길 탭 웹뷰. 메인이 받을 자리면 null.
    unsafe fn drag_target(main: *mut AnyObject, info: *mut AnyObject) -> *mut AnyObject {
        unsafe {
            let parent: *mut AnyObject = msg_send![main, superview];
            if parent.is_null() {
                return null_mut();
            }
            let at: NSPoint = msg_send![info, draggingLocation];
            let p: NSPoint = msg_send![parent, convertPoint: at, fromView: null_mut::<AnyObject>()];
            if on_overlay(main, parent, p) {
                return null_mut();
            }
            tab_under(main, parent, p)
        }
    }

    /// 메인이 받은 끌기를 `target`(null이면 메인 자신)의 원래 구현으로 보낸다.
    fn who(this: *mut AnyObject, target: *mut AnyObject) -> *mut AnyObject {
        if target.is_null() { this } else { target }
    }

    extern "C-unwind" fn drag_entered(
        this: *mut AnyObject,
        cmd: Sel,
        info: *mut AnyObject,
    ) -> usize {
        let f: OpFn = unsafe { std::mem::transmute(orig().entered) };
        if !is_main(this) {
            return f(this, cmd, info);
        }
        let target = unsafe { drag_target(this, info) };
        DRAG.store(target as usize, Ordering::Relaxed);
        f(who(this, target), cmd, info)
    }

    extern "C-unwind" fn drag_updated(
        this: *mut AnyObject,
        cmd: Sel,
        info: *mut AnyObject,
    ) -> usize {
        let f: OpFn = unsafe { std::mem::transmute(orig().updated) };
        if !is_main(this) {
            return f(this, cmd, info);
        }
        let target = unsafe { drag_target(this, info) };
        let current = DRAG.load(Ordering::Relaxed) as *mut AnyObject;
        if target != current {
            // 경계를 넘었다: 앞 받는 쪽은 나가고 새 받는 쪽은 들어온다.
            let exited: VoidFn = unsafe { std::mem::transmute(orig().exited) };
            exited(who(this, current), sel!(draggingExited:), info);
            DRAG.store(target as usize, Ordering::Relaxed);
            let entered: OpFn = unsafe { std::mem::transmute(orig().entered) };
            return entered(who(this, target), sel!(draggingEntered:), info);
        }
        f(who(this, target), cmd, info)
    }

    extern "C-unwind" fn drag_exited(this: *mut AnyObject, cmd: Sel, info: *mut AnyObject) {
        let f: VoidFn = unsafe { std::mem::transmute(orig().exited) };
        if !is_main(this) {
            return f(this, cmd, info);
        }
        let target = DRAG.swap(0, Ordering::Relaxed) as *mut AnyObject;
        f(who(this, target), cmd, info)
    }

    extern "C-unwind" fn drag_prepare(
        this: *mut AnyObject,
        cmd: Sel,
        info: *mut AnyObject,
    ) -> Bool {
        let f: BoolFn = unsafe { std::mem::transmute(orig().prepare) };
        let target = if is_main(this) {
            DRAG.load(Ordering::Relaxed) as *mut AnyObject
        } else {
            null_mut()
        };
        f(who(this, target), cmd, info)
    }

    extern "C-unwind" fn drag_perform(
        this: *mut AnyObject,
        cmd: Sel,
        info: *mut AnyObject,
    ) -> Bool {
        let f: BoolFn = unsafe { std::mem::transmute(orig().perform) };
        let target = if is_main(this) {
            DRAG.load(Ordering::Relaxed) as *mut AnyObject
        } else {
            null_mut()
        };
        f(who(this, target), cmd, info)
    }

    extern "C-unwind" fn drag_conclude(this: *mut AnyObject, cmd: Sel, info: *mut AnyObject) {
        let f: VoidFn = unsafe { std::mem::transmute(orig().conclude) };
        let target = if is_main(this) {
            DRAG.swap(0, Ordering::Relaxed) as *mut AnyObject
        } else {
            null_mut()
        };
        f(who(this, target), cmd, info)
    }

    /// 메인 웹뷰를 기억하고 웹뷰 클래스의 메서드를 바꿔 넣는다. 여러 번 불러도 한 번만 한다. `pressed`는 사용자가 누른 탭 웹뷰의
    /// 포인터를 받는다.
    pub fn install(main: *mut c_void, pressed: impl Fn(usize) + Send + Sync + 'static) {
        if main.is_null() {
            return;
        }
        let _ = PRESSED.set(Box::new(pressed));
        let _ = MAIN.compare_exchange(0, main as usize, Ordering::Relaxed, Ordering::Relaxed);
        ORIG.get_or_init(|| {
            // `main`은 살아 있는 WKWebView다. KVO가 붙으면 객체의 클래스는 KVO 클래스라 그 위(바탕 클래스)를 바꾼다.
            let mut cls: &AnyClass = unsafe { &*(main as *mut AnyObject) }.class();
            while cls
                .name()
                .to_bytes()
                .windows(15)
                .any(|w| w == b"NSKVONotifying_")
            {
                match cls.superclass() {
                    Some(s) => cls = s,
                    None => break,
                }
            }
            let implementation = |s: Sel| -> Imp {
                cls.instance_method(s)
                    .expect("WKWebView가 가진 메서드다")
                    .implementation()
            };
            let o = Orig {
                hit: implementation(sel!(hitTest:)),
                entered: implementation(sel!(draggingEntered:)),
                updated: implementation(sel!(draggingUpdated:)),
                exited: implementation(sel!(draggingExited:)),
                prepare: implementation(sel!(prepareForDragOperation:)),
                perform: implementation(sel!(performDragOperation:)),
                conclude: implementation(sel!(concludeDragOperation:)),
                pointer: pointer_selectors()
                    .into_iter()
                    .map(|s| (s, implementation(s)))
                    .collect(),
            };
            let target = cls as *const AnyClass as *mut AnyClass;
            let put = |s: Sel, imp: Imp, types: &CStr| unsafe {
                class_replaceMethod(target, s, imp, types.as_ptr() as *const c_char);
            };
            unsafe {
                put(
                    sel!(hitTest:),
                    std::mem::transmute::<HitFn, Imp>(hit),
                    c"@@:{CGPoint=dd}",
                );
                put(
                    sel!(draggingEntered:),
                    std::mem::transmute::<OpFn, Imp>(drag_entered),
                    c"Q@:@",
                );
                put(
                    sel!(draggingUpdated:),
                    std::mem::transmute::<OpFn, Imp>(drag_updated),
                    c"Q@:@",
                );
                put(
                    sel!(draggingExited:),
                    std::mem::transmute::<VoidFn, Imp>(drag_exited),
                    c"v@:@",
                );
                put(
                    sel!(prepareForDragOperation:),
                    std::mem::transmute::<BoolFn, Imp>(drag_prepare),
                    c"B@:@",
                );
                put(
                    sel!(performDragOperation:),
                    std::mem::transmute::<BoolFn, Imp>(drag_perform),
                    c"B@:@",
                );
                put(
                    sel!(concludeDragOperation:),
                    std::mem::transmute::<VoidFn, Imp>(drag_conclude),
                    c"v@:@",
                );
            }
            for s in pointer_selectors() {
                unsafe { put(s, std::mem::transmute::<VoidFn, Imp>(pointer), c"v@:@") };
            }
            o
        });
    }

    /// 탭 웹뷰를 같은 부모 안에서 메인 바로 아래로 옮긴다.
    pub fn sink(tab: *mut c_void) {
        let main = MAIN.load(Ordering::Relaxed) as *mut AnyObject;
        if main.is_null() || tab.is_null() {
            return;
        }
        // 둘 다 살아 있는 뷰다(메인은 앱이 끝날 때까지, 탭은 with_webview 클로저 안).
        unsafe {
            let tab = tab as *mut AnyObject;
            let parent: *mut AnyObject = msg_send![tab, superview];
            let main_parent: *mut AnyObject = msg_send![main, superview];
            if parent.is_null() || parent != main_parent {
                tracing::warn!("탭 웹뷰가 메인과 같은 부모에 있지 않아 아래로 옮기지 못했다");
                return;
            }
            // NSWindowBelow = -1
            let _: () = msg_send![parent, addSubview: tab, positioned: -1isize, relativeTo: main];
        }
    }

    /// 클릭을 받지 않는 흐림 판 클래스(흐림 판이 아래 탭 웹뷰로 갈 클릭을 가로채지 않게).
    fn glass_class() -> &'static AnyClass {
        static CLASS: OnceLock<&'static AnyClass> = OnceLock::new();
        extern "C-unwind" fn no_hit(
            _this: *mut AnyObject,
            _cmd: Sel,
            _p: NSPoint,
        ) -> *mut AnyObject {
            null_mut()
        }
        CLASS.get_or_init(|| {
            let mut b = ClassBuilder::new(c"ErganeLayerGlass", class!(NSVisualEffectView))
                .expect("한 번만 등록한다");
            unsafe { b.add_method(sel!(hitTest:), no_hit as HitFn) };
            b.register()
        })
    }

    /// 위에 뜬 면의 사각형과 흐림 판 자리를 바꾼다. `main`은 메인 웹뷰다.
    pub fn set_overlays(
        main: *mut c_void,
        hits: Vec<[f64; 4]>,
        holes: Vec<[f64; 4]>,
        glass: &[Glass],
    ) {
        *HITS.lock().unwrap() = hits;
        *HOLES.lock().unwrap() = holes;
        if main.is_null() {
            return;
        }
        // `main`은 with_webview가 넘긴 살아 있는 메인 웹뷰다. 판은 alloc/init(+1) 뒤 부모가 붙잡고(+1), 뗄 때 둘 다 놓는다.
        unsafe {
            let main = main as *mut AnyObject;
            let parent: *mut AnyObject = msg_send![main, superview];
            for v in GLASS.lock().unwrap().drain(..) {
                let v = v as *mut AnyObject;
                let _: () = msg_send![v, removeFromSuperview];
                let _: () = msg_send![v, release];
            }
            if parent.is_null() {
                return;
            }
            let zoom: f64 = msg_send![main, pageZoom];
            let cls = glass_class();
            for g in glass {
                let r = NSRect::new(
                    NSPoint::new(g.x * zoom, g.y * zoom),
                    NSSize::new(g.width * zoom, g.height * zoom),
                );
                let frame: NSRect = msg_send![main, convertRect: r, toView: parent];
                let alloc: *mut AnyObject = msg_send![cls, alloc];
                let v: *mut AnyObject = msg_send![alloc, initWithFrame: frame];
                let _: () = msg_send![v, setMaterial: 13isize]; // NSVisualEffectMaterialHUDWindow
                let _: () = msg_send![v, setBlendingMode: 1isize]; // NSVisualEffectBlendingModeWithinWindow
                let _: () = msg_send![v, setState: 1isize]; // NSVisualEffectStateActive
                let _: () = msg_send![v, setWantsLayer: true];
                let layer: *mut AnyObject = msg_send![v, layer];
                if !layer.is_null() && g.radius > 0.0 {
                    let _: () = msg_send![layer, setCornerRadius: g.radius * zoom];
                    let _: () = msg_send![layer, setMasksToBounds: true];
                    // 판 뷰는 뒤집히지 않아 MinY가 아래다: 왼쪽 위 = MinXMaxY(4), 오른쪽 위 = MaxXMaxY(8),
                    // 왼쪽 아래 = MinXMinY(1), 오른쪽 아래 = MaxXMinY(2).
                    let mut mask = 0usize;
                    if g.corners & 1 != 0 {
                        mask |= 4;
                    }
                    if g.corners & 2 != 0 {
                        mask |= 8;
                    }
                    if g.corners & 4 != 0 {
                        mask |= 1;
                    }
                    if g.corners & 8 != 0 {
                        mask |= 2;
                    }
                    let _: () = msg_send![layer, setMaskedCorners: mask];
                }
                let _: () = msg_send![parent, addSubview: v, positioned: -1isize, relativeTo: main];
                GLASS.lock().unwrap().push(v as usize);
            }
        }
    }

    /// 메인 웹뷰를 키보드 초점으로 삼는다(앱 화면의 입력 칸에 초점이 갔는데 키가 탭 웹뷰로 가고 있을 때).
    pub fn focus_main(main: *mut c_void) {
        if main.is_null() {
            return;
        }
        // `main`은 살아 있는 메인 웹뷰다.
        unsafe {
            let main = main as *mut AnyObject;
            let window: *mut AnyObject = msg_send![main, window];
            if window.is_null() {
                return;
            }
            let first: *mut AnyObject = msg_send![window, firstResponder];
            if first != main {
                let _: Bool = msg_send![window, makeFirstResponder: main];
            }
        }
    }
}

#[cfg(not(target_os = "macos"))]
mod imp {
    use std::ffi::c_void;

    use super::Glass;

    pub fn install(_main: *mut c_void, _pressed: impl Fn(usize) + Send + Sync + 'static) {}
    pub fn sink(_tab: *mut c_void) {}
    pub fn set_overlays(
        _main: *mut c_void,
        _hits: Vec<[f64; 4]>,
        _holes: Vec<[f64; 4]>,
        _glass: &[Glass],
    ) {
    }
    pub fn focus_main(_main: *mut c_void) {}
}

pub use imp::{focus_main, install, set_overlays, sink};

#[cfg(test)]
mod tests {
    use super::contains;

    // 잡는 결함: 위에 뜬 면 자리 판정이 x · y를 바꿔 보거나 가장자리를 잘못 넣어, 면을 누른 클릭이 아래 탭 웹뷰로 새거나 면 밖
    // 클릭이 앱 화면에 막힌다. 사각형은 [x, y, 폭, 높이]이고 왼쪽 · 위 변은 안, 오른쪽 · 아래 변은 밖이다.
    #[test]
    fn a_point_is_on_an_overlay_only_inside_its_rect() {
        let rects = [[100.0, 50.0, 200.0, 30.0]];
        assert!(contains(&rects, 100.0, 50.0));
        assert!(contains(&rects, 299.0, 79.0));
        assert!(!contains(&rects, 300.0, 60.0));
        assert!(!contains(&rects, 150.0, 80.0));
        assert!(!contains(&rects, 60.0, 150.0));
    }
}
