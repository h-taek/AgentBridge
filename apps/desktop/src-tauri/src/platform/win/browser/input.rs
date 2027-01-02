//! 탭 웹뷰에 입력 넣기. DevTools 프로토콜의 입력은 창의 초점과 앞에 있는 앱을 바꾸지 않고 그 탭에만 닿는다(spec/02 6.10절).

use std::cell::Cell;

use serde_json::{Value, json};
use tokio::sync::oneshot;

use super::super::View;
use super::{cdp, stage};
use crate::browser::input::{ALT, Button, CMD, CTRL, Input, SHIFT, modifiers};
use crate::error::{AppError, AppResult};

const MOUSE: &str = "Input.dispatchMouseEvent";
const KEY: &str = "Input.dispatchKeyEvent";

#[derive(Debug, PartialEq)]
pub struct Key {
    /// KeyboardEvent의 `key`와 `code`.
    key: String,
    code: String,
    /// 가상 키 코드(VK_*).
    vk: u16,
    text: String,
    flags: u64,
}

/// 이름 있는 키: (이름, `key`이자 `code`, VK, 넣는 글자).
const NAMED: [(&str, &str, u16, &str); 26] = [
    ("enter", "Enter", 13, "\r"),
    ("tab", "Tab", 9, ""),
    ("escape", "Escape", 27, ""),
    ("backspace", "Backspace", 8, ""),
    ("delete", "Delete", 46, ""),
    ("space", "Space", 32, " "),
    ("arrowup", "ArrowUp", 38, ""),
    ("arrowdown", "ArrowDown", 40, ""),
    ("arrowleft", "ArrowLeft", 37, ""),
    ("arrowright", "ArrowRight", 39, ""),
    ("home", "Home", 36, ""),
    ("end", "End", 35, ""),
    ("pageup", "PageUp", 33, ""),
    ("pagedown", "PageDown", 34, ""),
    ("f1", "F1", 112, ""),
    ("f2", "F2", 113, ""),
    ("f3", "F3", 114, ""),
    ("f4", "F4", 115, ""),
    ("f5", "F5", 116, ""),
    ("f6", "F6", 117, ""),
    ("f7", "F7", 118, ""),
    ("f8", "F8", 119, ""),
    ("f9", "F9", 120, ""),
    ("f10", "F10", 121, ""),
    ("f11", "F11", 122, ""),
    ("f12", "F12", 123, ""),
];
/// 글자 키 가운데 이름이 글자와 다른 것: (글자, `code`, VK).
const SIGNS: [(char, &str, u16); 11] = [
    ('=', "Equal", 0xBB),
    ('-', "Minus", 0xBD),
    ('[', "BracketLeft", 0xDB),
    (']', "BracketRight", 0xDD),
    ('\\', "Backslash", 0xDC),
    (';', "Semicolon", 0xBA),
    ('\'', "Quote", 0xDE),
    (',', "Comma", 0xBC),
    ('.', "Period", 0xBE),
    ('/', "Slash", 0xBF),
    ('`', "Backquote", 0xC0),
];

/// `ctrl+shift+z` 같은 글을 읽는다.
pub fn chord(input: &str) -> AppResult<Key> {
    let mut parts: Vec<&str> = input.split('+').collect();
    let name = parts.pop().unwrap_or_default();
    let flags = modifiers(parts.into_iter())?;
    // 수식키와 함께면 글자를 넣지 않고 명령으로만 쓰인다.
    let typed = |text: &str| {
        if flags & (CTRL | ALT | CMD) == 0 {
            text.to_string()
        } else {
            String::new()
        }
    };
    let lower = name.to_ascii_lowercase();
    if let Some((_, code, vk, text)) = NAMED.iter().find(|(n, ..)| *n == lower) {
        let key = if *code == "Space" { " " } else { code };
        return Ok(Key {
            key: key.into(),
            code: (*code).into(),
            vk: *vk,
            text: typed(text),
            flags,
        });
    }
    let mut chars = name.chars();
    let (Some(c), None) = (chars.next(), chars.next()) else {
        return Err(AppError::invalid(format!("모르는 키: {name}")));
    };
    let upper = c.to_ascii_uppercase();
    let (code, vk) = match c {
        _ if upper.is_ascii_uppercase() => (format!("Key{upper}"), upper as u16),
        '0'..='9' => (format!("Digit{c}"), c as u16),
        _ => SIGNS
            .iter()
            .find(|(sign, ..)| *sign == c)
            .map_or((String::new(), 0), |(_, code, vk)| ((*code).into(), *vk)),
    };
    let text = if flags & SHIFT != 0 {
        name.to_uppercase()
    } else {
        name.to_string()
    };
    Ok(Key {
        key: text.clone(),
        code,
        vk,
        text: typed(&text),
        flags,
    })
}

/// CDP의 수식키.
fn bits(flags: u64) -> u8 {
    [(ALT, 1), (CTRL, 2), (CMD, 4), (SHIFT, 8)]
        .iter()
        .filter(|(flag, _)| flags & flag != 0)
        .map(|(_, bit)| bit)
        .sum()
}

fn press(key: &Key) -> [(&'static str, Value); 2] {
    let event = |kind: &str, text: &str| {
        json!({
            "type": kind, "modifiers": bits(key.flags), "key": key.key, "code": key.code,
            "windowsVirtualKeyCode": key.vk, "text": text, "unmodifiedText": text,
        })
    };
    let down = if key.text.is_empty() {
        "rawKeyDown"
    } else {
        "keyDown"
    };
    [(KEY, event(down, &key.text)), (KEY, event("keyUp", ""))]
}

/// 글자 하나. 자판에 없는 글자도 그대로 들어간다.
fn letter(c: char) -> Key {
    if c == '\n' {
        return chord("enter").expect("아는 키다");
    }
    Key {
        key: c.into(),
        code: String::new(),
        vk: 0,
        text: c.into(),
        flags: 0,
    }
}

fn mouse(kind: &str, x: f64, y: f64, button: &str, clicks: u8, flags: u64) -> Value {
    let held = match button {
        "left" => 1,
        "right" => 2,
        _ => 0,
    };
    json!({
        "type": kind, "x": x, "y": y, "button": button, "clickCount": clicks,
        "buttons": if kind == "mouseReleased" { 0 } else { held }, "modifiers": bits(flags),
    })
}

/// 검사한 입력을 넣고 페이지가 다 받으면 `done`에 답한다.
pub fn send(view: View, input: Input, done: oneshot::Sender<AppResult<()>>) {
    let scale = stage::input_scale(&view);
    let mouse = |kind: &str, x: f64, y: f64, button: &str, clicks: u8, flags: u64| {
        mouse(kind, x * scale, y * scale, button, clicks, flags)
    };
    let calls = match input {
        Input::Click {
            x,
            y,
            button,
            count,
            mods,
        } => {
            let button = match button {
                Button::Left => "left",
                Button::Right => "right",
            };
            let flags = modifiers(mods.iter().map(String::as_str)).unwrap_or_default();
            (1..=count)
                .flat_map(|n| {
                    ["mousePressed", "mouseReleased"]
                        .map(|kind| (MOUSE, mouse(kind, x, y, button, n, flags)))
                })
                .collect()
        }
        Input::Move { x, y } => vec![(MOUSE, mouse("mouseMoved", x, y, "none", 0, 0))],
        Input::Drag { x0, y0, x1, y1 } => {
            let at = |x: f64, y: f64| (x * scale, y * scale);
            return drag(view, at(x0, y0), at(x1, y1), done);
        }
        Input::Scroll { x, y, dx, dy } => {
            let mut event = mouse("mouseWheel", x, y, "none", 0, 0);
            event["deltaX"] = json!(dx);
            event["deltaY"] = json!(dy);
            vec![(MOUSE, event)]
        }
        Input::Text { text } => text.chars().flat_map(|c| press(&letter(c))).collect(),
        Input::Key { chord: binding } => match chord(&binding) {
            Ok(key) => press(&key).into(),
            Err(e) => return drop(done.send(Err(e))),
        },
    };
    if calls.is_empty() {
        return drop(done.send(Ok(())));
    }
    cdp::all(&view, calls, |sent| drop(done.send(sent)));
}

thread_local! {
    /// 에이전트가 끌다가 페이지가 시작한 끌어 놓기의 내용.
    static DRAGGED: Cell<Option<Value>> = const { Cell::new(None) };
}

/// 탭마다 한 번 건다.
pub fn listen(view: &View) {
    cdp::listen(view, "Input.dragIntercepted", |event| {
        DRAGGED.set(Some(event["data"].clone()));
    });
}

/// 끄는 동안에는 페이지가 시작한 끌어 놓기를 시스템에 넘기지 않는다. 넘기면 사용자의 마우스가 그것을 끌게 된다.
fn drag(view: View, from: (f64, f64), to: (f64, f64), done: oneshot::Sender<AppResult<()>>) {
    const INTERCEPT: &str = "Input.setInterceptDrags";
    DRAGGED.set(None);
    let at = |kind: &str, (x, y): (f64, f64)| (MOUSE, mouse(kind, x, y, "left", 1, 0));
    let mut calls = vec![
        (INTERCEPT, json!({ "enabled": true })),
        at("mousePressed", from),
    ];
    for i in 1..=10 {
        let t = f64::from(i) / 10.0;
        let point = (from.0 + (to.0 - from.0) * t, from.1 + (to.1 - from.1) * t);
        calls.push(at("mouseMoved", point));
    }
    // 페이지가 끌어 놓기를 시작했다는 알림은 이동의 답보다 조금 늦게 온다.
    let settle = json!({
        "expression": "new Promise((done) => setTimeout(done, 50))", "awaitPromise": true,
    });
    calls.push(("Runtime.evaluate", settle));
    let next = view.clone();
    cdp::all(&view, calls, move |moved| {
        let mut rest: Vec<(&str, Value)> = Vec::new();
        if let Some(data) = DRAGGED.take() {
            for kind in ["dragEnter", "dragOver", "drop"] {
                let event = json!({ "type": kind, "x": to.0, "y": to.1, "data": data });
                rest.push(("Input.dispatchDragEvent", event));
            }
        }
        rest.push((MOUSE, mouse("mouseReleased", to.0, to.1, "left", 1, 0)));
        rest.push((INTERCEPT, json!({ "enabled": false })));
        cdp::all(&next, rest, |dropped| {
            let _ = done.send(moved.and(dropped));
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    // 잡는 결함: 수식키와 함께 누른 글자가 입력 칸에 들어가거나, 다른 키 코드가 가서 복사 · 붙여넣기 대신 다른 일이 일어난다.
    // 기대값은 UI Events의 `code`와 winuser.h의 VK_*다.
    #[test]
    fn a_chord_presses_the_right_key_without_typing_it() {
        let copy = chord("ctrl+c").unwrap();
        assert_eq!((copy.code.as_str(), copy.vk), ("KeyC", 0x43));
        assert_eq!(copy.text, "");
        assert_eq!(chord("shift+a").unwrap().text, "A");
        assert_eq!(chord("Enter").unwrap().text, "\r");
        assert_eq!(chord("/").unwrap().vk, 0xBF);
        assert!(chord("F13").is_err());
    }
}
