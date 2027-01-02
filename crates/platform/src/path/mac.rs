use std::io;
use std::path::{Component, Path, PathBuf};

use unicode_normalization::UnicodeNormalization;

use super::NameError;

pub fn real(path: &Path) -> io::Result<PathBuf> {
    std::fs::canonicalize(path)
}

pub fn normal(path: &Path) -> PathBuf {
    let abs = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("/"))
            .join(path)
    };
    let mut out = PathBuf::from("/");
    for part in abs.components() {
        match part {
            Component::Normal(name) => out.push(name),
            Component::ParentDir => {
                out.pop();
            }
            _ => {}
        }
    }
    out
}

pub fn native(path: &Path) -> PathBuf {
    path.to_path_buf()
}

pub fn stored(path: &Path) -> String {
    path.to_string_lossy().nfc().collect()
}

pub fn name_error(_name: &str) -> Option<NameError> {
    None
}

pub fn clean_name(name: &str) -> String {
    name.to_owned()
}
