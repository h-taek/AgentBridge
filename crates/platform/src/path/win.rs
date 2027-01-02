use std::io;
use std::path::{Path, PathBuf};

use super::{NameError, text};

pub fn real(path: &Path) -> io::Result<PathBuf> {
    Ok(shaped(std::fs::canonicalize(path)?))
}

pub fn normal(path: &Path) -> PathBuf {
    shaped(std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf()))
}

/// 글로 읽을 수 없는 이름(짝이 없는 대리 글자)이 든 경로는 그대로 둔다.
fn shaped(path: PathBuf) -> PathBuf {
    match path.to_str().and_then(text::read) {
        Some(read) => read.into(),
        None => path,
    }
}

pub fn native(path: &Path) -> PathBuf {
    match path.to_str() {
        Some(text) => text.replace('/', "\\").into(),
        None => path.to_path_buf(),
    }
}

pub fn stored(path: &Path) -> String {
    let text = path.to_string_lossy();
    text::read(&text).unwrap_or_else(|| text.replace('\\', "/"))
}

fn forbidden(c: char) -> bool {
    matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') || (c as u32) < 0x20
}

/// 첫 점 앞이 장치의 이름인가.
fn reserved(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or(name).trim_end();
    let stem = stem.to_ascii_uppercase();
    if ["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$"].contains(&stem.as_str()) {
        return true;
    }
    let number = stem
        .strip_prefix("COM")
        .or_else(|| stem.strip_prefix("LPT"));
    number.is_some_and(|n| {
        let mut chars = n.chars();
        matches!(chars.next(), Some('1'..='9' | '¹' | '²' | '³')) && chars.next().is_none()
    })
}

pub fn name_error(name: &str) -> Option<NameError> {
    if let Some(c) = name.chars().find(|&c| forbidden(c)) {
        Some(NameError::Character(c))
    } else if reserved(name) {
        Some(NameError::Reserved)
    } else {
        name.ends_with(['.', ' ']).then_some(NameError::End)
    }
}

pub fn clean_name(name: &str) -> String {
    let mut clean: String = name
        .chars()
        .map(|c| if forbidden(c) { '-' } else { c })
        .collect();
    if clean.ends_with(['.', ' ']) {
        clean.pop();
        clean.push('-');
    }
    if reserved(&clean) {
        clean.insert(0, '-');
    }
    clean
}
