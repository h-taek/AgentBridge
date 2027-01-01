//! 페이지의 대화상자.

use serde_json::Value;

use super::super::View;

pub fn hook(_main: View) -> bool {
    true
}

pub fn register(_view: View, _tab: String, _sink: Box<dyn Fn(&str, Value)>) {}

pub fn answer(_id: &str, _accept: bool, _text: Option<String>) -> bool {
    false
}

pub fn close(_view: View) {}
