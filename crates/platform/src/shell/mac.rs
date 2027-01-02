use std::path::PathBuf;

use super::Shell;
use crate::env::Env;

pub fn default_shell(env: &Env) -> PathBuf {
    env.get("SHELL")
        .filter(|s| !s.is_empty())
        .map_or_else(|| PathBuf::from("/bin/zsh"), PathBuf::from)
}

pub fn shells(_env: &Env) -> Vec<Shell> {
    ["/bin/zsh", "/bin/bash", "/bin/sh"]
        .map(|path| Shell {
            path: path.into(),
            name: path.into(),
        })
        .into()
}

pub fn split(line: &str) -> Option<Vec<String>> {
    shell_words::split(line).ok()
}
