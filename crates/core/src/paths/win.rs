use std::path::{Path, PathBuf};

pub fn hermes_home(home: &Path) -> PathBuf {
    home.join("AppData/Local/hermes")
}
