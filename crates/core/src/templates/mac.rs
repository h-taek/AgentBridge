use std::path::Path;

/// 스킬에서 윈도우의 줄을 싣는가.
pub const WINDOWS: bool = false;

pub fn run_command(cli: &Path) -> String {
    crate::shell::quote(&run_word(cli))
}

pub fn run_word(cli: &Path) -> String {
    cli.to_string_lossy().into_owned()
}
