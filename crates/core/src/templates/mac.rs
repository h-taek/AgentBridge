use std::path::Path;

pub fn run_command(cli: &Path) -> String {
    crate::shell::quote(&run_word(cli))
}

pub fn run_word(cli: &Path) -> String {
    cli.to_string_lossy().into_owned()
}
