//! WKWebView에 창을 거치지 않고 입력을 전달한다.
//!
//! 에이전트의 입력은 그 탭 웹뷰에만 닿는다(spec/02 6.10절).
//! - 페이지가 쓰지 않은 키는 WebKit이 `[NSApp sendEvent:]`로 앱에 되돌린다. 그대로 두면 창의 초점(사용자가 치던 칸)과 앱 메뉴가 그
//!   키를 받는다. 그래서 넣는 키마다 표시를 달고, 되돌아온 것은 앱의 키 모니터(keys/mod.rs)가 `returned`로 걸러 버린다.
//! - 입력기는 사용자의 것이다. 에이전트의 키와 누름은 입력기를 거치지 않는다(`bypass_input_method`).
use crate::error::{AppError, AppResult};
use serde::Deserialize;

#[derive(Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Input {
    Click {
        x: f64,
        y: f64,
        button: Button,
        count: u8,
        mods: Vec<String>,
    },
    Move {
        x: f64,
        y: f64,
    },
    Drag {
        x0: f64,
        y0: f64,
        x1: f64,
        y1: f64,
    },
    Scroll {
        x: f64,
        y: f64,
        dx: f64,
        dy: f64,
    },
    Text {
        text: String,
    },
    Key {
        chord: String,
    },
}
#[derive(Debug, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Button {
    Left,
    Right,
}

const SHIFT: u64 = 1 << 17;
const CTRL: u64 = 1 << 18;
const ALT: u64 = 1 << 19;
const CMD: u64 = 1 << 20;

fn modifiers<'a>(mods: impl Iterator<Item = &'a str>) -> AppResult<u64> {
    let mut flags = 0;
    for m in mods {
        flags |= match m.to_ascii_lowercase().as_str() {
            "cmd" => CMD,
            "shift" => SHIFT,
            "alt" => ALT,
            "ctrl" => CTRL,
            _ => return Err(AppError::invalid(format!("모르는 수식키: {m}"))),
        };
    }
    Ok(flags)
}

#[derive(Debug, PartialEq)]
struct Key {
    code: u16,
    text: String,
    flags: u64,
}
fn chord(input: &str) -> AppResult<Key> {
    let mut parts: Vec<&str> = input.split('+').collect();
    let name = parts.pop().unwrap_or_default();
    let flags = modifiers(parts.into_iter())?;
    let lower = name.to_ascii_lowercase();
    let (code, text) = match lower.as_str() {
        "enter" => (36, "\r"),
        "tab" => (48, "\t"),
        "escape" => (53, "\u{1b}"),
        "backspace" => (51, "\u{7f}"),
        "delete" => (117, "\u{f728}"),
        "space" => (49, " "),
        "arrowup" => (126, "\u{f700}"),
        "arrowdown" => (125, "\u{f701}"),
        "arrowleft" => (123, "\u{f702}"),
        "arrowright" => (124, "\u{f703}"),
        "home" => (115, "\u{f729}"),
        "end" => (119, "\u{f72b}"),
        "pageup" => (116, "\u{f72c}"),
        "pagedown" => (121, "\u{f72d}"),
        "f1" => (122, "\u{f704}"),
        "f2" => (120, "\u{f705}"),
        "f3" => (99, "\u{f706}"),
        "f4" => (118, "\u{f707}"),
        "f5" => (96, "\u{f708}"),
        "f6" => (97, "\u{f709}"),
        "f7" => (98, "\u{f70a}"),
        "f8" => (100, "\u{f70b}"),
        "f9" => (101, "\u{f70c}"),
        "f10" => (109, "\u{f70d}"),
        "f11" => (103, "\u{f70e}"),
        "f12" => (111, "\u{f70f}"),
        _ if name.chars().count() == 1 => {
            let code = match lower.as_str() {
                "a" => 0,
                "s" => 1,
                "d" => 2,
                "f" => 3,
                "h" => 4,
                "g" => 5,
                "z" => 6,
                "x" => 7,
                "c" => 8,
                "v" => 9,
                "b" => 11,
                "q" => 12,
                "w" => 13,
                "e" => 14,
                "r" => 15,
                "y" => 16,
                "t" => 17,
                "1" => 18,
                "2" => 19,
                "3" => 20,
                "4" => 21,
                "6" => 22,
                "5" => 23,
                "=" => 24,
                "9" => 25,
                "7" => 26,
                "-" => 27,
                "8" => 28,
                "0" => 29,
                "]" => 30,
                "o" => 31,
                "u" => 32,
                "[" => 33,
                "i" => 34,
                "p" => 35,
                "l" => 37,
                "j" => 38,
                "'" => 39,
                "k" => 40,
                ";" => 41,
                "\\" => 42,
                "," => 43,
                "/" => 44,
                "n" => 45,
                "m" => 46,
                "." => 47,
                "`" => 50,
                _ => 0,
            };
            let text = if flags & SHIFT != 0 {
                name.to_uppercase()
            } else {
                name.to_string()
            };
            return Ok(Key { code, text, flags });
        }
        _ => return Err(AppError::invalid(format!("모르는 키: {name}"))),
    };
    Ok(Key {
        code,
        text: text.into(),
        flags,
    })
}

#[derive(Debug, PartialEq)]
enum Edit {
    SelectAll,
    Copy,
    Cut,
    Paste,
}
/// 페이지가 쓰지 않은 키 가운데 앱의 편집 메뉴가 하던 명령.
fn edit_command(flags: u64, code: u16) -> Option<Edit> {
    if flags != CMD {
        return None;
    }
    match code {
        0 => Some(Edit::SelectAll),
        8 => Some(Edit::Copy),
        7 => Some(Edit::Cut),
        9 => Some(Edit::Paste),
        _ => None,
    }
}

/// 원점은 나중에 흉내 뷰의 자리 보정에 쓰고, 현재는 (0, 0)이다.
fn point(x: f64, y: f64, zoom: f64, height: f64, origin: (f64, f64), flipped: bool) -> (f64, f64) {
    (
        origin.0 + x * zoom,
        origin.1 + if flipped { y * zoom } else { height - y * zoom },
    )
}

impl Input {
    fn validate(&self) -> AppResult<()> {
        let finite = |v: &[f64]| v.iter().all(|v| v.is_finite());
        match self {
            Self::Click {
                x, y, count, mods, ..
            } if finite(&[*x, *y]) && (1..=3).contains(count) => {
                modifiers(mods.iter().map(String::as_str))?;
            }
            Self::Move { x, y } if finite(&[*x, *y]) => {}
            Self::Drag { x0, y0, x1, y1 } if finite(&[*x0, *y0, *x1, *y1]) => {}
            Self::Scroll { x, y, dx, dy }
                if finite(&[*x, *y, *dx, *dy])
                    && dx.abs() <= i32::MAX as f64
                    && dy.abs() <= i32::MAX as f64 => {}
            Self::Text { .. } => {}
            Self::Key { chord: binding } => {
                chord(binding)?;
            }
            _ => return Err(AppError::invalid("입력 값이 올바르지 않다")),
        }
        Ok(())
    }
}

#[cfg(target_os = "macos")]
mod mac {
    use super::*;
    use objc2::{
        class,
        ffi::{
            OBJC_ASSOCIATION_RETAIN_NONATOMIC, class_replaceMethod, objc_getAssociatedObject,
            objc_setAssociatedObject,
        },
        msg_send,
        runtime::{AnyClass, AnyObject, Imp, Sel},
        sel,
    };
    use objc2_foundation::{NSPoint, NSRect};
    use std::{
        ffi::{c_char, c_void},
        ptr::null_mut,
        sync::{
            OnceLock,
            atomic::{AtomicBool, Ordering},
        },
    };

    /// 에이전트가 넣은 키 이벤트에 그 탭 웹뷰를 매다는 자리(주소만 쓴다).
    static AGENT_KEY: u8 = 0;
    /// 지금 에이전트의 입력을 웹뷰에 넣는 중이다(메인 스레드).
    static SENDING: AtomicBool = AtomicBool::new(false);
    static INPUT_CONTEXT: OnceLock<Imp> = OnceLock::new();
    type ContextFn = extern "C-unwind" fn(*mut AnyObject, Sel) -> *mut AnyObject;

    fn agent_key() -> *const c_void {
        &raw const AGENT_KEY as *const c_void
    }

    extern "C-unwind" fn input_context(this: *mut AnyObject, cmd: Sel) -> *mut AnyObject {
        if SENDING.load(Ordering::Relaxed) {
            return null_mut();
        }
        let f: ContextFn = unsafe {
            std::mem::transmute(*INPUT_CONTEXT.get().expect("bypass_input_method가 담았다"))
        };
        f(this, cmd)
    }

    /// 에이전트의 입력을 넣는 동안 웹뷰가 입력기를 쓰지 않게 한다. WebKit은 입력 문맥이 없으면 키를 자판 배열로만 푼다. WebKit의
    /// 비공개 메서드라 없으면 입력기를 거친다.
    pub fn bypass_input_method(cls: &AnyClass) {
        let name = sel!(_web_superInputContext);
        let Some(method) = cls.instance_method(name) else {
            tracing::warn!("WebKit에 입력 문맥 메서드가 없어 에이전트의 입력이 입력기를 거친다");
            return;
        };
        INPUT_CONTEXT.get_or_init(|| {
            let original = method.implementation();
            unsafe {
                class_replaceMethod(
                    cls as *const AnyClass as *mut AnyClass,
                    name,
                    std::mem::transmute::<ContextFn, Imp>(input_context),
                    c"@@:".as_ptr() as *const c_char,
                );
            }
            original
        });
    }

    /// 앱이 받은 키가 에이전트가 탭에 넣은 것인가. 그러면 부른 쪽은 그 키를 버린다. 앱 메뉴가 하던 편집 명령(⌘A · ⌘C · ⌘X · ⌘V)은
    /// 그 탭에서 한다.
    pub fn returned(event: &AnyObject) -> bool {
        unsafe {
            let event = event as *const AnyObject as *mut AnyObject;
            let view = objc_getAssociatedObject(event, agent_key()) as *mut AnyObject;
            if view.is_null() {
                return false;
            }
            let flags: usize = msg_send![event, modifierFlags];
            let code: u16 = msg_send![event, keyCode];
            if let Some(command) = edit_command(flags as u64, code) {
                let sel = match command {
                    Edit::SelectAll => sel!(selectAll:),
                    Edit::Copy => sel!(copy:),
                    Edit::Cut => sel!(cut:),
                    Edit::Paste => sel!(paste:),
                };
                let _: *mut AnyObject =
                    msg_send![view, performSelector: sel, withObject: null_mut::<AnyObject>()];
            }
            true
        }
    }
    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGEventCreateScrollWheelEvent2(
            source: *const c_void,
            units: u32,
            count: u32,
            dy: i32,
            dx: i32,
            dz: i32,
        ) -> *mut c_void;
        fn CGEventSetLocation(event: *mut c_void, location: NSPoint);
        fn CFRelease(obj: *const c_void);
    }
    unsafe fn ns(s: &str) -> *mut AnyObject {
        unsafe {
            let obj: *mut AnyObject = msg_send![class!(NSString), alloc];
            let obj: *mut AnyObject =
                msg_send![obj, initWithBytes:s.as_ptr(), length:s.len(), encoding:4usize];
            msg_send![obj, autorelease]
        }
    }
    unsafe fn key(view: *mut AnyObject, key: &Key, down: bool, window: isize) {
        unsafe {
            let text = ns(&key.text);
            let event: *mut AnyObject = msg_send![class!(NSEvent), keyEventWithType:if down {10usize} else {11usize}, location:NSPoint::new(0.0, 0.0), modifierFlags:key.flags as usize, timestamp:0.0f64, windowNumber:window, context:null_mut::<AnyObject>(), characters:text, charactersIgnoringModifiers:text, isARepeat:false, keyCode:key.code];
            objc_setAssociatedObject(event, agent_key(), view, OBJC_ASSOCIATION_RETAIN_NONATOMIC);
            if down {
                let _: () = msg_send![view, keyDown:event];
            } else {
                let _: () = msg_send![view, keyUp:event];
            }
        }
    }
    pub fn send(ptr: *mut c_void, input: Input) -> AppResult<()> {
        input.validate()?;
        SENDING.store(true, Ordering::Relaxed);
        let sent = deliver(ptr, input);
        SENDING.store(false, Ordering::Relaxed);
        sent
    }
    fn deliver(ptr: *mut c_void, input: Input) -> AppResult<()> {
        unsafe {
            let view = ptr as *mut AnyObject;
            let window: *mut AnyObject = msg_send![view, window];
            if window.is_null() {
                return Err(AppError::invalid("웹뷰 창이 없다"));
            }
            let number: isize = msg_send![window, windowNumber];
            let bounds: NSRect = msg_send![view, bounds];
            let zoom = super::super::native::page_zoom(ptr);
            let flipped: bool = msg_send![view, isFlipped];
            let window_point = |x: f64, y: f64| -> NSPoint {
                let (x, y) = point(x, y, zoom, bounds.size.height, (0.0, 0.0), flipped);
                msg_send![view, convertPoint:NSPoint::new(x,y), toView:null_mut::<AnyObject>()]
            };
            let mouse = |kind: usize,
                         x: f64,
                         y: f64,
                         flags: u64,
                         clicks: isize|
             -> *mut AnyObject {
                msg_send![class!(NSEvent), mouseEventWithType:kind, location:window_point(x,y), modifierFlags:flags as usize, timestamp:0.0f64, windowNumber:number, context:null_mut::<AnyObject>(), eventNumber:0isize, clickCount:clicks, pressure:1.0f32]
            };
            match input {
                Input::Click {
                    x,
                    y,
                    button,
                    count,
                    mods,
                } => {
                    let flags = modifiers(mods.iter().map(String::as_str))?;
                    for n in 1..=count {
                        match button {
                            Button::Left => {
                                let _: () =
                                    msg_send![view, mouseDown:mouse(1,x,y,flags,n as isize)];
                                let _: () = msg_send![view, mouseUp:mouse(2,x,y,flags,n as isize)];
                            }
                            Button::Right => {
                                let _: () =
                                    msg_send![view, rightMouseDown:mouse(3,x,y,flags,n as isize)];
                                let _: () =
                                    msg_send![view, rightMouseUp:mouse(4,x,y,flags,n as isize)];
                            }
                        }
                    }
                }
                Input::Move { x, y } => {
                    let process: *mut AnyObject = msg_send![class!(NSProcessInfo), processInfo];
                    let timestamp: f64 = msg_send![process, systemUptime];
                    let event: *mut AnyObject = msg_send![class!(NSEvent), mouseEventWithType:6usize, location:window_point(x,y), modifierFlags:0usize, timestamp:timestamp, windowNumber:number, context:null_mut::<AnyObject>(), eventNumber:0isize, clickCount:0isize, pressure:0.0f32];
                    if event.is_null() {
                        return Err(AppError::invalid("마우스 이동 이벤트를 만들지 못했다"));
                    }
                    let _: () = msg_send![view, mouseDragged:event];
                }
                Input::Drag { x0, y0, x1, y1 } => {
                    let _: () = msg_send![view, mouseDown:mouse(1,x0,y0,0,1)];
                    for i in 1..=10 {
                        let t = f64::from(i) / 10.0;
                        let _: () =
                            msg_send![view, mouseDragged:mouse(6,x0+(x1-x0)*t,y0+(y1-y0)*t,0,1)];
                    }
                    let _: () = msg_send![view, mouseUp:mouse(2,x1,y1,0,1)];
                }
                Input::Scroll { x, y, dx, dy } => {
                    let event = CGEventCreateScrollWheelEvent2(
                        null_mut(),
                        1,
                        2,
                        -(dy.round() as i32),
                        -(dx.round() as i32),
                        0,
                    );
                    if event.is_null() {
                        return Err(AppError::invalid("스크롤 이벤트를 만들지 못했다"));
                    }
                    let screen: NSPoint = msg_send![window, convertPointToScreen:window_point(x,y)];
                    let main_screen: *mut AnyObject = msg_send![class!(NSScreen), screens];
                    let first: *mut AnyObject = msg_send![main_screen, firstObject];
                    let frame: NSRect = msg_send![first, frame];
                    CGEventSetLocation(event, NSPoint::new(screen.x, frame.size.height - screen.y));
                    let ns_event: *mut AnyObject =
                        msg_send![class!(NSEvent), eventWithCGEvent:event];
                    if ns_event.is_null() {
                        CFRelease(event);
                        return Err(AppError::invalid("스크롤 이벤트를 변환하지 못했다"));
                    }
                    let _: () = msg_send![view, scrollWheel:ns_event];
                    CFRelease(event);
                }
                Input::Text { text } => {
                    for c in text.chars() {
                        let k = Key {
                            code: 0,
                            text: c.to_string(),
                            flags: 0,
                        };
                        key(view, &k, true, number);
                        key(view, &k, false, number);
                    }
                }
                Input::Key { chord: binding } => {
                    let k = chord(&binding)?;
                    key(view, &k, true, number);
                    key(view, &k, false, number);
                }
            }
        }
        Ok(())
    }
}
#[cfg(target_os = "macos")]
pub use mac::{bypass_input_method, returned, send};
#[cfg(not(target_os = "macos"))]
pub fn send(_: *mut std::ffi::c_void, _: Input) -> AppResult<()> {
    Err(AppError::invalid("macOS에서만 된다"))
}

#[cfg(test)]
mod tests {
    use super::*;
    // 잡는 결함: 단축키의 수식키나 macOS 키 코드가 잘못되어 다른 키가 눌린다.
    #[test]
    fn parses_chord_and_rejects_unknown_key() {
        assert_eq!(
            chord("cmd+shift+z").unwrap(),
            Key {
                code: 6,
                text: "Z".into(),
                flags: CMD | SHIFT
            }
        );
        assert!(chord("F13").is_err());
        assert_eq!(chord("ArrowUp").unwrap().code, 126);
    }
    // 잡는 결함: 페이지 배율이나 뷰의 isFlipped 방향을 무시해 다른 곳을 누른다.
    #[test]
    fn converts_css_to_view_coordinates() {
        assert_eq!(
            point(10.0, 20.0, 2.0, 200.0, (3.0, 4.0), false),
            (23.0, 164.0)
        );
        assert_eq!(
            point(10.0, 20.0, 2.0, 200.0, (3.0, 4.0), true),
            (23.0, 44.0)
        );
    }
}
