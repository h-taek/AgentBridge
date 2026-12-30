//! `keys_*` 명령: 브라우저 탭 같은 자식 웹뷰에 초점이 있어도 앱이 받는 단축키(spec/02 6.8절).
//!
//! 자식 웹뷰의 키 입력은 그 웹 페이지로만 가서 메인 웹뷰의 단축키 수신(`listenKeybindings`)이 보지 못한다. 그래서 macOS가 키 입력을
//! 웹뷰에 넘기기 전에 앱 단위로 한 번 본다(`NSEvent` 로컬 모니터). 초점이 앱 화면(메인 창과 새 창)이 아닌 웹뷰에 있고 눌린 키가 화면이 맡긴
//! 단축키면, 그 입력을 페이지에 넘기지 않고 메인 웹뷰에 `keys:command { id }`로 알린다. 페이지는 이 길에 닿지 못한다(페이지가 만든
//! 키 이벤트는 웹 프로세스 안에만 있고 이 모니터를 지나지 않는다).
//!
//! 메인 웹뷰에서도 ⌘A 하나는 앱 메뉴의 '전체 선택'이 먼저 가져가 화면의 키 이벤트로 오지 않는다. 편집 칸에서는 그대로 두면 되지만
//! 터미널은 그것으로 골라지지 않으므로, 터미널에 초점이 있는 동안(`keys_claim_select_all`)은 여기서 받아 `keys:select-all`로 알린다.
//!
//! 에이전트가 브라우저 탭에 넣은 키를 페이지가 쓰지 않으면 WebKit이 앱으로 되돌린다. 사용자의 칸이나 앱 메뉴가 받지 않게 여기서 버린다
//! (browser/input.rs).
//!
//! 화면이 `keys_reserve`로 단축키 목록(명령 id와 단축키 글)을 통째로 넘긴다. 메인 문서를 새로 불러오면 다시 넘긴다.

use std::sync::{Arc, Mutex};

use serde::Deserialize;
use serde_json::json;
use tauri::{AppHandle, Emitter, Manager, Runtime, State, ipc::Invoke};

use crate::error::{AppError, AppResult};

const MAIN: &str = "main";
/// 화면에 알리는 명령 실행 이벤트.
pub const COMMAND_EVENT: &str = "keys:command";
/// 초점이 있는 터미널에 전체 선택을 시키는 이벤트.
const SELECT_ALL_EVENT: &str = "keys:select-all";

// NSEventModifierFlags
const SHIFT: u64 = 1 << 17;
const CTRL: u64 = 1 << 18;
const ALT: u64 = 1 << 19;
const CMD: u64 = 1 << 20;
/// 단축키 비교에 쓰는 수식키. Caps Lock·fn 등은 보지 않는다.
pub const MOD_MASK: u64 = SHIFT | CTRL | ALT | CMD;

/// 단축키 글의 키 이름(화면 `keyOf`가 내는 글자) → macOS 자판 위치 코드(kVK_*). 화면처럼 자판 배열과 입력기에 상관없이 위치로 맞춘다.
const KEY_CODES: [(&str, u16); 52] = [
    ("a", 0),
    ("s", 1),
    ("d", 2),
    ("f", 3),
    ("h", 4),
    ("g", 5),
    ("z", 6),
    ("x", 7),
    ("c", 8),
    ("v", 9),
    ("b", 11),
    ("q", 12),
    ("w", 13),
    ("e", 14),
    ("r", 15),
    ("y", 16),
    ("t", 17),
    ("1", 18),
    ("2", 19),
    ("3", 20),
    ("4", 21),
    ("6", 22),
    ("5", 23),
    ("=", 24),
    ("9", 25),
    ("7", 26),
    ("-", 27),
    ("8", 28),
    ("0", 29),
    ("]", 30),
    ("o", 31),
    ("u", 32),
    ("[", 33),
    ("i", 34),
    ("p", 35),
    ("enter", 36),
    ("l", 37),
    ("j", 38),
    ("'", 39),
    ("k", 40),
    (";", 41),
    ("\\", 42),
    (",", 43),
    ("/", 44),
    ("n", 45),
    ("m", 46),
    (".", 47),
    ("tab", 48),
    ("space", 49),
    ("`", 50),
    ("backspace", 51),
    ("escape", 53),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Chord {
    /// `MOD_MASK` 안의 수식키.
    pub flags: u64,
    pub key_code: u16,
}

/// 'Shift+Ctrl+Tab' 같은 단축키 글(화면 registry.ts와 같은 형식)을 읽는다.
pub fn parse(binding: &str) -> AppResult<Chord> {
    let parts: Vec<&str> = binding.split('+').collect();
    let (mods, key) = parts.split_at(parts.len() - 1);
    let key = key[0];
    let mut flags = 0;
    for m in mods {
        flags |= match m.to_ascii_lowercase().as_str() {
            "shift" => SHIFT,
            "ctrl" => CTRL,
            "alt" => ALT,
            "cmd" => CMD,
            _ => {
                return Err(AppError::invalid(format!("모르는 수식키: {binding}"))
                    .with_text("keys.invalid", [("binding", binding.to_string())]));
            }
        };
    }
    let key = key.to_ascii_lowercase();
    let key_code = KEY_CODES
        .iter()
        .find(|(name, _)| *name == key)
        .map(|(_, code)| *code)
        .ok_or_else(|| {
            AppError::invalid(format!("모르는 키: {binding}"))
                .with_text("keys.invalid", [("binding", binding.to_string())])
        })?;
    Ok(Chord { flags, key_code })
}

#[derive(Default)]
struct Inner {
    reserved: Vec<(Chord, String)>,
    /// 앱 화면 웹뷰(메인 창과 새 창, WKWebView)의 주소. 초점이 이 웹뷰 안이면 화면이 직접 받으므로 건드리지 않는다.
    hosts: Vec<usize>,
    /// 터미널에 초점이 있어 ⌘A를 화면이 받는다.
    select_all: bool,
}

#[derive(Default, Clone)]
pub struct Keys(Arc<Mutex<Inner>>);

impl Keys {
    /// 눌린 키(수식키 플래그 전체와 자판 위치 코드)에 맞는 맡긴 명령의 id.
    pub fn command_for(&self, flags: u64, key_code: u16) -> Option<String> {
        let pressed = Chord {
            flags: flags & MOD_MASK,
            key_code,
        };
        let inner = self.0.lock().unwrap();
        inner
            .reserved
            .iter()
            .find(|(c, _)| *c == pressed)
            .map(|(_, id)| id.clone())
    }

    pub fn add_host(&self, view: usize) {
        self.0.lock().unwrap().hosts.push(view);
    }

    pub fn remove_host(&self, view: usize) {
        self.0.lock().unwrap().hosts.retain(|v| *v != view);
    }

    /// 앱 화면에서 눌린 키가 터미널이 받을 ⌘A인가.
    fn takes_select_all(&self, flags: u64, key_code: u16) -> bool {
        self.0.lock().unwrap().select_all && flags & MOD_MASK == CMD && key_code == 0
    }
}

#[derive(Deserialize)]
struct Reserved {
    id: String,
    binding: String,
}

/// 자식 웹뷰에 초점이 있어도 앱이 받을 단축키를 통째로 바꾼다.
#[tauri::command]
fn keys_reserve(keys: State<'_, Keys>, bindings: Vec<Reserved>) -> AppResult<()> {
    let parsed = bindings
        .into_iter()
        .map(|b| Ok((parse(&b.binding)?, b.id)))
        .collect::<AppResult<Vec<_>>>()?;
    keys.0.lock().unwrap().reserved = parsed;
    Ok(())
}

/// 터미널이 초점을 얻고 잃을 때 부른다. 켜져 있는 동안 메인 웹뷰의 ⌘A를 `keys:select-all`로 알린다.
#[tauri::command]
fn keys_claim_select_all(keys: State<'_, Keys>, on: bool) {
    keys.0.lock().unwrap().select_all = on;
}

pub fn handler<R: Runtime>() -> impl Fn(Invoke<R>) -> bool + Send + Sync + 'static {
    tauri::generate_handler![keys_reserve, keys_claim_select_all]
}

pub fn init<R: Runtime>(app: &AppHandle<R>) -> AppResult<()> {
    app.manage(Keys::default());
    Ok(())
}

/// 키 입력 모니터를 건다. 메인 창을 만든 뒤 앱의 `setup`(메인 스레드)에서 한 번 부른다 — 메인 웹뷰의 주소가 필요하고 AppKit은
/// 메인 스레드에서만 부른다.
#[cfg(target_os = "macos")]
pub fn watch<R: Runtime>(app: &AppHandle<R>) {
    let keys = app.state::<Keys>().inner().clone();
    let Some(webview) = app.get_webview(MAIN) else {
        tracing::warn!("메인 웹뷰가 없어 브라우저 탭 안 단축키를 받지 못한다");
        return;
    };
    let main = keys.clone();
    if let Err(e) = webview.with_webview(move |platform| {
        main.add_host(platform.inner() as usize);
    }) {
        tracing::warn!("메인 웹뷰를 찾지 못해 브라우저 탭 안 단축키를 받지 못한다: {e}");
        return;
    }
    let handle = app.clone();
    native::watch(move |flags, key_code, focused_view| {
        let ours = keys.0.lock().unwrap().hosts.contains(&focused_view);
        if focused_view == 0 {
            return false;
        }
        if ours {
            let take = keys.takes_select_all(flags, key_code);
            if take && let Err(e) = handle.emit_to(MAIN, SELECT_ALL_EVENT, ()) {
                tracing::warn!("전체 선택을 화면에 알리지 못했다: {e}");
            }
            return take;
        }
        let Some(id) = keys.command_for(flags, key_code) else {
            return false;
        };
        if let Err(e) = handle.emit_to(MAIN, COMMAND_EVENT, json!({ "id": id })) {
            tracing::warn!("단축키를 화면에 알리지 못했다: {e}");
        }
        true
    });
}

pub fn on_exit<R: Runtime>(_app: &AppHandle<R>) {}

#[cfg(target_os = "macos")]
mod native {
    use block2::RcBlock;
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};

    /// NSEventMaskKeyDown
    const KEY_DOWN_MASK: u64 = 1 << 10;

    /// 초점 응답자에서 위로 올라가며 처음 만나는 WKWebView의 주소. 웹뷰 밖이면 0.
    unsafe fn focused_web_view(event: &AnyObject) -> usize {
        unsafe {
            let window: *mut AnyObject = msg_send![event, window];
            if window.is_null() {
                return 0;
            }
            let mut v: *mut AnyObject = msg_send![&*window, firstResponder];
            while !v.is_null() {
                let is_view: bool = msg_send![&*v, isKindOfClass: class!(NSView)];
                if !is_view {
                    return 0;
                }
                let is_web: bool = msg_send![&*v, isKindOfClass: class!(WKWebView)];
                if is_web {
                    return v as usize;
                }
                v = msg_send![&*v, superview];
            }
            0
        }
    }

    /// 앱의 키 입력(keyDown)을 웹뷰에 넘기기 전에 본다. `take(수식키, 자판 위치, 초점 웹뷰 주소)`가 참이면 그 입력을 버린다.
    /// 앱이 사는 동안 둔다.
    pub fn watch(take: impl Fn(u64, u16, usize) -> bool + 'static) {
        let block = RcBlock::new(move |event: *mut AnyObject| -> *mut AnyObject {
            if event.is_null() {
                return event;
            }
            // 이 블록 안의 `unsafe`는 "AppKit이 넘긴 event가 살아 있는 NSEvent다"에 기댄다.
            if crate::browser::returned_agent_key(unsafe { &*event }) {
                return std::ptr::null_mut();
            }
            let (flags, key_code, view) = unsafe {
                let e = &*event;
                let flags: usize = msg_send![e, modifierFlags];
                let key_code: u16 = msg_send![e, keyCode];
                (flags as u64, key_code, focused_web_view(e))
            };
            if take(flags, key_code, view) {
                std::ptr::null_mut()
            } else {
                event
            }
        });
        unsafe {
            let monitor: *mut AnyObject = msg_send![
                class!(NSEvent),
                addLocalMonitorForEventsMatchingMask: KEY_DOWN_MASK,
                handler: &*block
            ];
            if monitor.is_null() {
                tracing::warn!("키 입력 모니터를 걸지 못했다");
                return;
            }
            // 모니터는 앱이 끝날 때까지 둔다. 돌려받은 객체를 붙잡아 풀리지 않게 한다.
            let _: *mut AnyObject = msg_send![&*monitor, retain];
        }
        std::mem::forget(block);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // 잡는 결함: 화면이 넘긴 단축키 글을 다른 수식키나 다른 자판 위치로 읽어, 브라우저 탭 안에서 그 키가 안 먹거나 엉뚱한 키가 명령을 부른다.
    // 기대값은 macOS Events.h의 kVK_* 코드와 NSEventModifierFlags다.
    #[test]
    fn reads_bindings_as_the_screen_writes_them() {
        assert_eq!(
            parse("Shift+Ctrl+Tab").unwrap(),
            Chord {
                flags: SHIFT | CTRL,
                key_code: 48
            }
        );
        assert_eq!(
            parse("Cmd+,").unwrap(),
            Chord {
                flags: CMD,
                key_code: 43
            }
        );
        assert_eq!(
            parse("Shift+Cmd+W").unwrap(),
            Chord {
                flags: SHIFT | CMD,
                key_code: 13
            }
        );
        assert!(parse("Hyper+W").is_err());
    }

    // 잡는 결함: Caps Lock·fn 같은 다른 플래그가 켜진 채 누르면 맞는 단축키가 안 맞거나, ⌃Tab에 ⇧가 더해진 입력이 ⌃Tab 명령을 부른다.
    #[test]
    fn matches_only_the_exact_modifiers() {
        let keys = Keys::default();
        keys.0.lock().unwrap().reserved = vec![(parse("Ctrl+Tab").unwrap(), "next".into())];
        const CAPS_LOCK: u64 = 1 << 16;
        assert_eq!(
            keys.command_for(CTRL | CAPS_LOCK, 48).as_deref(),
            Some("next")
        );
        assert_eq!(keys.command_for(CTRL | SHIFT, 48), None);
    }

    // 잡는 결함: 터미널에 초점이 없을 때도 ⌘A를 가로채 편집기와 입력 칸의 전체 선택이 안 된다.
    #[test]
    fn takes_select_all_only_while_a_terminal_claims_it() {
        let keys = Keys::default();
        assert!(!keys.takes_select_all(CMD, 0));
        keys.0.lock().unwrap().select_all = true;
        assert!(keys.takes_select_all(CMD, 0));
        assert!(!keys.takes_select_all(CMD | SHIFT, 0));
    }
}
