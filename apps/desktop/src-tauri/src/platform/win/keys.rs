//! 브라우저 탭에 초점이 있을 때의 앱 단축키.

use std::cell::RefCell;
use std::rc::Rc;

use webview2_com::AcceleratorKeyPressedEventHandler;
use webview2_com::Microsoft::Web::WebView2::Win32::{
    COREWEBVIEW2_KEY_EVENT_KIND, COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN,
    COREWEBVIEW2_KEY_EVENT_KIND_SYSTEM_KEY_DOWN, COREWEBVIEW2_PHYSICAL_KEY_STATUS,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, VIRTUAL_KEY, VK_CONTROL, VK_MENU, VK_SHIFT,
};

use super::{View, view_id};
use crate::keys::{ALT, CTRL, SHIFT};

/// 단축키 글의 키 이름(화면 `keyOf`가 내는 글자) → 자판 위치 코드(스캔 코드). 화면처럼 자판 배열과 입력기에 상관없이 위치로 맞춘다.
pub const CODES: [(&str, u16); 52] = [
    ("escape", 1),
    ("1", 2),
    ("2", 3),
    ("3", 4),
    ("4", 5),
    ("5", 6),
    ("6", 7),
    ("7", 8),
    ("8", 9),
    ("9", 10),
    ("0", 11),
    ("-", 12),
    ("=", 13),
    ("backspace", 14),
    ("tab", 15),
    ("q", 16),
    ("w", 17),
    ("e", 18),
    ("r", 19),
    ("t", 20),
    ("y", 21),
    ("u", 22),
    ("i", 23),
    ("o", 24),
    ("p", 25),
    ("[", 26),
    ("]", 27),
    ("enter", 28),
    ("a", 30),
    ("s", 31),
    ("d", 32),
    ("f", 33),
    ("g", 34),
    ("h", 35),
    ("j", 36),
    ("k", 37),
    ("l", 38),
    (";", 39),
    ("'", 40),
    ("`", 41),
    ("\\", 43),
    ("z", 44),
    ("x", 45),
    ("c", 46),
    ("v", 47),
    ("b", 48),
    ("n", 49),
    ("m", 50),
    (",", 51),
    (".", 52),
    ("/", 53),
    ("space", 57),
];

type Take = Rc<dyn Fn(u64, u16, usize) -> bool>;

thread_local! {
    static TAKE: RefCell<Option<Take>> = const { RefCell::new(None) };
}

/// 탭의 키 입력을 페이지에 넘기기 전에 본다. `take(수식키, 자판 위치, 웹뷰)`가 참이면 그 입력을 버린다. 수식키와 함께 누른 키와 기능
/// 키만 온다. 앱 화면의 키는 화면이 직접 받으므로 보지 않는다.
pub fn watch(take: impl Fn(u64, u16, usize) -> bool + 'static) {
    TAKE.set(Some(Rc::new(take)));
}

/// 새 탭 웹뷰의 키를 받는다.
pub fn listen(view: &View) {
    let id = view_id(view);
    let pressed = AcceleratorKeyPressedEventHandler::create(Box::new(move |_, args| {
        let Some(args) = args else { return Ok(()) };
        let mut kind = COREWEBVIEW2_KEY_EVENT_KIND::default();
        let mut status = COREWEBVIEW2_PHYSICAL_KEY_STATUS::default();
        // SAFETY: 이 알림이 넘긴 살아 있는 값이다.
        unsafe {
            args.KeyEventKind(&mut kind)?;
            args.PhysicalKeyStatus(&mut status)?;
        }
        let down = [
            COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN,
            COREWEBVIEW2_KEY_EVENT_KIND_SYSTEM_KEY_DOWN,
        ];
        let take = TAKE.with_borrow(Clone::clone);
        if let Some(take) = take.filter(|_| down.contains(&kind))
            && take(held(), status.ScanCode as u16, id)
        {
            // SAFETY: 위와 같다.
            unsafe { args.SetHandled(true)? };
        }
        Ok(())
    }));
    // SAFETY: 살아 있는 웹뷰다. 알림은 웹뷰와 함께 사라진다.
    if let Err(e) = unsafe { view.controller.add_AcceleratorKeyPressed(&pressed, &mut 0) } {
        tracing::warn!("브라우저 탭 안 단축키를 받지 못한다: {e}");
    }
}

/// 지금 눌린 수식키.
fn held() -> u64 {
    // SAFETY: 포인터 인자가 없다. 맨 위 비트가 눌려 있다는 뜻이다.
    let down = |key: VIRTUAL_KEY| unsafe { GetKeyState(i32::from(key.0)) < 0 };
    [(VK_SHIFT, SHIFT), (VK_CONTROL, CTRL), (VK_MENU, ALT)]
        .iter()
        .filter(|(key, _)| down(*key))
        .map(|(_, flag)| flag)
        .sum()
}

#[cfg(test)]
mod tests {
    use crate::keys::{CTRL, Chord, SHIFT, parse};

    // 잡는 결함: 단축키 글을 다른 자판 위치로 읽어, 브라우저 탭 안에서 그 키가 안 먹거나 엉뚱한 키가 명령을 부른다.
    // 기대값은 Microsoft의 키보드 스캔 코드 표(세트 1)다.
    #[test]
    fn reads_bindings_as_scan_codes() {
        let chord = |flags, key_code| Chord { flags, key_code };
        assert_eq!(parse("Shift+Ctrl+Tab").unwrap(), chord(SHIFT | CTRL, 0x0F));
        assert_eq!(parse("Ctrl+W").unwrap(), chord(CTRL, 0x11));
        assert_eq!(parse("Ctrl+,").unwrap(), chord(CTRL, 0x33));
    }
}
